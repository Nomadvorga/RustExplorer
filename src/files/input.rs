//! File gestures retain selection until a click or drag has been resolved.
use super::view::Page;
use std::collections::BTreeSet;
use windows::Win32::{Foundation::*, Graphics::Gdi::*};

pub enum Gesture {
    Checkbox {
        start: POINT,
        index: usize,
        ctrl: bool,
        shift: bool,
        cancelled: bool,
    },
    Item {
        start: POINT,
        index: usize,
        ctrl: bool,
        shift: bool,
        defer: bool,
        right: bool,
    },
    Rectangle {
        start: POINT,
        current: POINT,
        original: BTreeSet<usize>,
        ctrl: bool,
        shift: bool,
        moved: bool,
    },
}
#[derive(Default)]
pub struct Input {
    gesture: Option<Gesture>,
}
pub enum Movement {
    Idle,
    Changed,
    Transfer { right: bool },
}

impl Input {
    pub fn press(
        &mut self,
        page: &mut Page,
        point: POINT,
        index: Option<usize>,
        ctrl: bool,
        shift: bool,
        count: usize,
    ) {
        self.gesture = Some(if let Some(index) = index {
            if page.checkbox_hit(index, point) {
                self.gesture = Some(Gesture::Checkbox {
                    start: point,
                    index,
                    ctrl,
                    shift,
                    cancelled: false,
                });
                return;
            }
            let defer = ctrl || (!shift && page.selected.contains(&index));
            if !defer {
                page.click(Some(index), ctrl, shift, count);
            }
            Gesture::Item {
                start: point,
                index,
                ctrl,
                shift,
                defer,
                right: false,
            }
        } else {
            let original = page.selected.clone();
            if !ctrl && !shift {
                page.click(None, false, false, count);
            }
            let position = page.content_point(point);
            Gesture::Rectangle {
                start: position,
                current: position,
                original,
                ctrl,
                shift,
                moved: false,
            }
        });
    }
    pub fn press_right(&mut self, page: &mut Page, point: POINT, index: usize, count: usize) {
        // A context click on an existing selection keeps the complete group.
        // Right-dragging that group must transfer exactly the same paths.
        if !page.selected.contains(&index) {
            page.click(Some(index), false, false, count);
        }
        self.gesture = Some(Gesture::Item {
            start: point,
            index,
            ctrl: false,
            shift: false,
            defer: false,
            right: true,
        });
    }
    pub fn move_to(
        &mut self,
        page: &mut Page,
        point: POINT,
        threshold: (i32, i32),
        count: usize,
    ) -> Movement {
        let Some(gesture) = &mut self.gesture else {
            return Movement::Idle;
        };
        match gesture {
            Gesture::Checkbox {
                start, cancelled, ..
            } => {
                *cancelled |= (point.x - start.x).abs() >= threshold.0
                    || (point.y - start.y).abs() >= threshold.1;
                Movement::Idle
            }
            Gesture::Item {
                start,
                index,
                ctrl,
                shift,
                right,
                ..
            } => {
                if (point.x - start.x).abs() < threshold.0
                    && (point.y - start.y).abs() < threshold.1
                {
                    return Movement::Idle;
                }
                if !page.selected.contains(index) {
                    page.click(Some(*index), *ctrl, *shift, count);
                }
                let right = *right;
                self.gesture = None;
                Movement::Transfer { right }
            }
            Gesture::Rectangle {
                start,
                current,
                original,
                ctrl,
                shift,
                moved,
            } => {
                *current = page.content_point(point);
                *moved |= (current.x - start.x).abs() >= threshold.0
                    || (current.y - start.y).abs() >= threshold.1;
                if !*moved {
                    return Movement::Idle;
                }
                let touched = page.intersecting(*start, *current);
                page.selected = if *ctrl {
                    original.symmetric_difference(&touched).copied().collect()
                } else if *shift {
                    original.union(&touched).copied().collect()
                } else {
                    touched
                };
                Movement::Changed
            }
        }
    }
    pub fn finish(&mut self, page: &mut Page, count: usize) -> bool {
        let Some(gesture) = self.gesture.take() else {
            return false;
        };
        match gesture {
            Gesture::Checkbox {
                index,
                ctrl,
                shift,
                cancelled: false,
                ..
            } => {
                page.click(Some(index), ctrl || !shift, shift, count);
            }
            Gesture::Item {
                index,
                ctrl,
                shift,
                defer: true,
                ..
            } => page.click(Some(index), ctrl, shift, count),
            Gesture::Rectangle { moved: true, .. } => page.cursor = page.selected.first().copied(),
            _ => {}
        }
        true
    }
    pub fn finish_at(&mut self, page: &mut Page, point: POINT, count: usize) -> bool {
        if let Some(Gesture::Checkbox {
            index, cancelled, ..
        }) = &mut self.gesture
        {
            *cancelled |= !page.checkbox_hit(*index, point);
        }
        self.finish(page, count)
    }
    pub fn cancel(&mut self) {
        self.gesture = None;
    }
    pub fn active(&self) -> bool {
        self.gesture.is_some()
    }
    pub fn rectangle(&self) -> bool {
        matches!(self.gesture, Some(Gesture::Rectangle { .. }))
    }
    pub unsafe fn paint(&self, page: &Page, dc: HDC, body: RECT, _dark: bool, accent: u32) {
        let Some(Gesture::Rectangle {
            start,
            current,
            moved: true,
            ..
        }) = self.gesture
        else {
            return;
        };
        let rectangle = page.viewport_rectangle(start, current);
        if rectangle.right <= rectangle.left || rectangle.bottom <= rectangle.top {
            return;
        }
        let content = page.content_bounds();
        let saved = SaveDC(dc);
        IntersectClipRect(
            dc,
            body.left.max(content.left),
            body.top.max(content.top),
            body.right.min(content.right),
            body.bottom.min(content.bottom),
        );
        // A one-pixel source is enough for a constant alpha tint. Filenames
        // remain visible inside the selection rectangle.
        let source = CreateCompatibleDC(Some(dc));
        let bitmap = CreateCompatibleBitmap(dc, 1, 1);
        let old = SelectObject(source, bitmap.into());
        let brush = CreateSolidBrush(COLORREF(accent));
        FillRect(
            source,
            &RECT {
                left: 0,
                top: 0,
                right: 1,
                bottom: 1,
            },
            brush,
        );
        AlphaBlend(
            dc,
            rectangle.left,
            rectangle.top,
            rectangle.right - rectangle.left,
            rectangle.bottom - rectangle.top,
            source,
            0,
            0,
            1,
            1,
            BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 40,
                AlphaFormat: 0,
            },
        );
        FrameRect(dc, &rectangle, brush);
        SelectObject(source, old);
        DeleteObject(bitmap.into());
        DeleteObject(brush.into());
        DeleteDC(source);
        RestoreDC(dc, saved);
    }
}
