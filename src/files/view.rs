//! Arithmetic viewport: row count never affects painting or hit-test work.
use super::{media::Media, model::Entry};
use std::{collections::BTreeSet, time::Instant};
use windows::Win32::{
    Foundation::*, Graphics::Gdi::*, System::Time::FileTimeToSystemTime,
    UI::Input::KeyboardAndMouse::*,
};

struct Motion {
    from: f64,
    to: f64,
    start: Instant,
}
struct Fonts {
    main: HFONT,
    small: HFONT,
    dpi: i32,
}
impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.main.into());
            DeleteObject(self.small.into());
        }
    }
}
pub struct Page {
    pub selected: BTreeSet<usize>,
    pub cursor: Option<usize>,
    pub mode: i32,
    pub size: i32,
    anchor: Option<usize>,
    body: RECT,
    content: RECT,
    count: usize,
    scale: f32,
    scroll: f64,
    limit: f64,
    motion: Option<Motion>,
    row: i32,
    columns: usize,
    cell: i32,
    visible: Vec<(usize, RECT)>,
    fonts: Option<Fonts>,
    media: Media,
    dragging: Option<(i32, f64)>,
    thumb: RECT,
    typed: String,
    typed_at: Option<Instant>,
}
impl Default for Page {
    fn default() -> Self {
        Self {
            selected: BTreeSet::new(),
            cursor: None,
            mode: 4,
            size: 16,
            anchor: None,
            body: RECT::default(),
            content: RECT::default(),
            count: 0,
            scale: 1.,
            scroll: 0.,
            limit: 0.,
            motion: None,
            row: 24,
            columns: 1,
            cell: 0,
            visible: Vec::new(),
            fonts: None,
            media: Media::default(),
            dragging: None,
            thumb: RECT::default(),
            typed: String::new(),
            typed_at: None,
        }
    }
}
impl Page {
    pub fn set_owner(&mut self, owner: HWND) {
        self.media.owner(owner);
    }
    fn px(&self, n: i32) -> i32 {
        (n as f32 * self.scale).round() as i32
    }
    fn layout(&mut self) {
        self.content = self.body;
        if self.mode == 4 {
            self.content.top += self.px(30);
        }
        self.content.right = (self.content.right - self.px(12)).max(self.content.left + 1);
        let width = (self.content.right - self.content.left).max(1);
        let (cell, row) = match self.mode {
            4 => (width, self.px(24)),
            1 => (self.px((self.size + 30).max(96)), self.px(self.size + 48)),
            2 => (self.px(244), self.px(28)),
            3 => (self.px(192), self.px(30)),
            6 => (self.px(300), self.px(64)),
            8 => (width, self.px(68)),
            _ => (width, self.px(24)),
        };
        self.columns = if matches!(self.mode, 4 | 8) {
            1
        } else {
            (width / cell.max(1)).max(1) as usize
        };
        self.cell = if self.mode == 1 {
            width / self.columns as i32
        } else {
            cell.min(width)
        };
        self.row = row.max(1);
        let rows = self.count.div_ceil(self.columns);
        self.limit = (rows as f64 * self.row as f64
            - (self.content.bottom - self.content.top).max(1) as f64)
            .max(0.);
        self.scroll = self.scroll.clamp(0., self.limit);
        if let Some(motion) = &mut self.motion {
            motion.to = motion.to.clamp(0., self.limit);
        }
    }
    pub fn set_mode(&mut self, mode: i32, size: i32) {
        self.mode = mode;
        self.size = size.clamp(16, 256);
        self.motion = None;
        self.layout();
        if let Some(index) = self.cursor {
            self.ensure_visible(index);
        }
    }
    pub fn zoom(&mut self, delta: i32) {
        let step = if delta > 0 { 16 } else { -16 };
        if self.mode != 1 {
            self.set_mode(1, if delta > 0 { 96 } else { 48 });
        } else {
            self.set_mode(1, (self.size + step).clamp(32, 256));
        }
    }
    pub fn visible(&self) -> &[(usize, RECT)] {
        &self.visible
    }
    pub fn item_rect(&self, index: usize) -> Option<RECT> {
        if index >= self.count {
            return None;
        }
        let col = index % self.columns;
        let row = index / self.columns;
        let top = self.content.top + (row as f64 * self.row as f64 - self.scroll).round() as i32;
        let left = self.content.left + col as i32 * self.cell;
        Some(RECT {
            left,
            top,
            right: (left + self.cell).min(self.content.right),
            bottom: top + self.row,
        })
    }
    pub fn scroll_state(&self) -> (f64, f64) {
        let height = (self.content.bottom - self.content.top).max(1) as f64;
        (
            if self.limit > 0. {
                self.scroll / self.limit * 100.
            } else {
                0.
            },
            (height / (self.limit + height)).min(1.),
        )
    }
    pub fn scroll_to(&mut self, percent: f64) {
        self.motion = None;
        self.scroll = self.limit * percent.clamp(0., 100.) / 100.;
    }
    pub fn pause(&mut self) {
        if let Some(motion) = self.motion.take() {
            self.scroll = motion.to.clamp(0., self.limit);
        }
        self.release();
    }
    pub fn wheel(&mut self, delta: i32, animate: bool) -> bool {
        let target = self.motion.as_ref().map_or(self.scroll, |m| m.to);
        let next = (target
            - delta as f64 / 120. * self.row as f64 * if self.mode == 4 { 3. } else { 1.5 })
        .clamp(0., self.limit);
        if (next - self.scroll).abs() < 0.01 {
            return false;
        }
        if animate {
            self.motion = Some(Motion {
                from: self.scroll,
                to: next,
                start: Instant::now(),
            });
        } else {
            self.scroll = next;
            self.motion = None;
        }
        true
    }
    pub fn frame(&mut self) -> bool {
        let Some(motion) = &self.motion else {
            return false;
        };
        let t = (motion.start.elapsed().as_secs_f64() / 0.12).min(1.);
        self.scroll = motion.from + (motion.to - motion.from) * (1. - (1. - t).powi(3));
        if t >= 1. {
            self.motion = None;
        }
        true
    }
    pub fn ensure_visible(&mut self, index: usize) {
        if index >= self.count {
            return;
        }
        let top = (index / self.columns) as f64 * self.row as f64;
        let height = (self.content.bottom - self.content.top).max(1) as f64;
        if top < self.scroll {
            self.scroll = top;
        } else if top + self.row as f64 > self.scroll + height {
            self.scroll = top + self.row as f64 - height;
        }
        self.scroll = self.scroll.clamp(0., self.limit);
        self.motion = None;
    }
    pub fn click(&mut self, index: Option<usize>, ctrl: bool, shift: bool, count: usize) {
        let Some(index) = index.filter(|i| *i < count) else {
            if !ctrl && !shift {
                self.selected.clear();
            }
            return;
        };
        if shift {
            let anchor = self.anchor.or(self.cursor).unwrap_or(index);
            if !ctrl {
                self.selected.clear();
            }
            self.selected.extend(anchor.min(index)..=anchor.max(index));
        } else if ctrl {
            if !self.selected.insert(index) {
                self.selected.remove(&index);
            }
            self.anchor = Some(index);
        } else {
            self.selected.clear();
            self.selected.insert(index);
            self.anchor = Some(index);
        }
        self.cursor = Some(index);
    }
    pub fn key(&mut self, key: u16, ctrl: bool, shift: bool, count: usize) -> bool {
        let key = VIRTUAL_KEY(key);
        if ctrl && key == VK_A {
            self.selected = (0..count).collect();
            self.cursor = self.cursor.or((count > 0).then_some(0));
            return true;
        }
        if key == VK_ESCAPE {
            self.selected.clear();
            return true;
        }
        if key == VK_SPACE {
            if let Some(i) = self.cursor {
                self.click(Some(i), ctrl, shift, count);
            }
            return true;
        }
        if count == 0 {
            return matches!(
                key,
                VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_PRIOR | VK_NEXT
            );
        }
        let old = self.cursor.unwrap_or(0);
        let page = (((self.content.bottom - self.content.top).max(1) / self.row).max(1) as usize)
            * self.columns;
        let next = match key {
            VK_UP => old.saturating_sub(self.columns),
            VK_DOWN => (old + self.columns).min(count - 1),
            VK_LEFT => old.saturating_sub(1),
            VK_RIGHT => (old + 1).min(count - 1),
            VK_HOME => 0,
            VK_END => count - 1,
            VK_PRIOR => old.saturating_sub(page),
            VK_NEXT => (old + page).min(count - 1),
            _ => return false,
        };
        if ctrl && !shift {
            self.cursor = Some(next);
        } else {
            self.click(Some(next), false, shift, count);
        }
        self.ensure_visible(next);
        true
    }
    pub fn type_select(&mut self, letter: char, entries: &[Entry]) -> bool {
        if letter.is_control() || entries.is_empty() {
            return false;
        }
        let now = Instant::now();
        if self
            .typed_at
            .is_none_or(|last| now.duration_since(last).as_millis() > 1000)
        {
            self.typed.clear();
        }
        self.typed_at = Some(now);
        let letter = letter.to_lowercase().collect::<String>();
        let cycle = self.typed == letter;
        if !cycle {
            self.typed.push_str(&letter);
        }
        let first = self.cursor.map_or(0, |i| if cycle { i + 1 } else { i });
        let needle = self.typed.as_str();
        let found = (0..entries.len())
            .map(|offset| (first + offset) % entries.len())
            .find(|i| {
                let name = &entries[*i].name;
                if needle.is_ascii() {
                    name.get(..needle.len())
                        .is_some_and(|s| s.eq_ignore_ascii_case(needle))
                } else {
                    name.to_lowercase().starts_with(needle)
                }
            });
        if let Some(index) = found {
            self.click(Some(index), false, false, entries.len());
            self.ensure_visible(index);
        }
        true
    }
    pub fn begin_drag(&mut self, p: POINT) -> bool {
        if self.limit <= 0.
            || p.x < self.body.right - self.px(12)
            || p.y < self.content.top
            || p.y >= self.content.bottom
        {
            return false;
        }
        if p.y < self.thumb.top || p.y >= self.thumb.bottom {
            self.scroll = self.limit
                * ((p.y - self.content.top) as f64
                    / (self.content.bottom - self.content.top).max(1) as f64);
        }
        self.motion = None;
        self.dragging = Some((p.y, self.scroll));
        true
    }
    pub fn drag(&mut self, p: POINT) -> bool {
        let Some((start, scroll)) = self.dragging else {
            return false;
        };
        let travel =
            (self.content.bottom - self.content.top - (self.thumb.bottom - self.thumb.top)).max(1);
        self.scroll =
            (scroll + (p.y - start) as f64 / travel as f64 * self.limit).clamp(0., self.limit);
        true
    }
    pub fn release(&mut self) {
        self.dragging = None;
    }
    pub unsafe fn paint(
        &mut self,
        dc: HDC,
        body: RECT,
        entries: &[Entry],
        scale: f32,
        dark: bool,
        _accent: u32,
        mouse: POINT,
        focused: bool,
    ) -> Vec<(RECT, String)> {
        self.body = body;
        self.scale = scale;
        self.count = entries.len();
        self.layout();
        self.selected.retain(|i| *i < entries.len());
        let bg = if dark { 0x191919 } else { 0xffffff };
        let fg = if dark { 0xe8e8e8 } else { 0x191919 };
        let muted = if dark { 0xb6b6b6 } else { 0x666666 };
        crate::paint::fill(dc, body, bg, 0);
        let dpi = self.px(100);
        if self.fonts.as_ref().is_none_or(|f| f.dpi != dpi) {
            self.fonts = Some(Fonts {
                main: crate::paint::font(self.px(12), false, false),
                small: crate::paint::font(self.px(11), false, false),
                dpi,
            });
        }
        let old_font = SelectObject(dc, self.fonts.as_ref().unwrap().main.into());
        SetBkMode(dc, TRANSPARENT);
        let mut hits = vec![(body, "file:background".into())];
        let width = self.content.right - self.content.left;
        let name_width = (width * 54 / 100).max(self.px(180)).min(width);
        let date_width = self.px(170).min((width - name_width).max(0));
        let type_width = self.px(135).min((width - name_width - date_width).max(0));
        let boundaries = [
            self.content.left,
            self.content.left + name_width,
            self.content.left + name_width + date_width,
            self.content.left + name_width + date_width + type_width,
            self.content.right,
        ];
        if self.mode == 4 {
            for (i, name) in ["Имя", "Дата изменения", "Тип", "Размер"]
                .iter()
                .enumerate()
            {
                let rect = RECT {
                    left: boundaries[i],
                    top: body.top,
                    right: boundaries[i + 1],
                    bottom: self.content.top,
                };
                if inside(rect, mouse) {
                    crate::paint::fill(dc, rect, if dark { 0x292929 } else { 0xf2f2f2 }, 0);
                }
                draw_text(
                    dc,
                    inset(rect, self.px(12), 0),
                    name,
                    muted,
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                );
                hits.push((rect, format!("file:sort:{i}")));
            }
            crate::paint::fill(
                dc,
                RECT {
                    top: self.content.top - 1,
                    bottom: self.content.top,
                    ..self.content
                },
                if dark { 0x292929 } else { 0xe5e5e5 },
                0,
            );
        }
        self.visible.clear();
        let first_row = (self.scroll / self.row as f64).floor() as usize;
        let rows = ((self.content.bottom - self.content.top).max(1) as usize)
            .div_ceil(self.row as usize)
            + 1;
        let end = ((first_row + rows) * self.columns).min(entries.len());
        for index in (first_row * self.columns).min(entries.len())..end {
            let rect = self.item_rect(index).unwrap();
            if rect.bottom > self.content.top && rect.top < self.content.bottom {
                self.visible.push((index, rect));
            }
        }
        let edge = self
            .px(if self.mode == 1 {
                self.size
            } else if self.mode == 6 {
                48
            } else if self.mode == 8 {
                40
            } else {
                16
            })
            .max(8);
        self.media.prepare(entries, &self.visible, edge);
        let source = CreateCompatibleDC(Some(dc));
        let saved = SaveDC(dc);
        IntersectClipRect(
            dc,
            self.content.left,
            self.content.top,
            self.content.right,
            self.content.bottom,
        );
        for (index, rect) in &self.visible {
            let entry = &entries[*index];
            let rect = *rect;
            let selected = self.selected.contains(index);
            if selected || inside(rect, mouse) {
                crate::paint::fill(
                    dc,
                    inset(rect, self.px(2), self.px(1)),
                    if selected {
                        if dark {
                            0x4a3930
                        } else {
                            0xfbe6d8
                        }
                    } else if dark {
                        0x303030
                    } else {
                        0xf2f2f2
                    },
                    self.px(4),
                );
            }
            let icon = if self.mode == 1 {
                RECT {
                    left: rect.left + (rect.right - rect.left - edge) / 2,
                    top: rect.top + self.px(5),
                    right: rect.left + (rect.right - rect.left + edge) / 2,
                    bottom: rect.top + self.px(5) + edge,
                }
            } else {
                RECT {
                    left: rect.left + self.px(12),
                    top: rect.top + (self.row - edge) / 2,
                    right: rect.left + self.px(12) + edge,
                    bottom: rect.top + (self.row + edge) / 2,
                }
            };
            if !self.media.draw(dc, source, entry, edge, icon) {
                // A cheap geometry placeholder is replaced by the actual system
                // icon/thumbnail as soon as the background STA returns it.
                crate::paint::fill(
                    dc,
                    inset(icon, edge / 6, edge / 6),
                    if entry.is_dir {
                        0x4eb6e8
                    } else {
                        if dark {
                            0x777777
                        } else {
                            0xbbbbbb
                        }
                    },
                    self.px(2),
                );
            }
            if self.mode == 1 {
                draw_text(
                    dc,
                    RECT {
                        left: rect.left + self.px(6),
                        top: icon.bottom + self.px(3),
                        right: rect.right - self.px(6),
                        bottom: rect.bottom - self.px(3),
                    },
                    &entry.name,
                    fg,
                    DT_CENTER | DT_WORDBREAK | DT_END_ELLIPSIS,
                );
            } else {
                let name_right = if self.mode == 4 {
                    boundaries[1]
                } else {
                    rect.right
                };
                draw_text(
                    dc,
                    RECT {
                        left: icon.right + self.px(8),
                        top: rect.top,
                        right: name_right - self.px(8),
                        bottom: if matches!(self.mode, 6 | 8) {
                            rect.top + self.row / 2
                        } else {
                            rect.bottom
                        },
                    },
                    &entry.name,
                    fg,
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                );
                if self.mode == 4 {
                    draw_text(
                        dc,
                        inset(
                            RECT {
                                left: boundaries[1],
                                right: boundaries[2],
                                ..rect
                            },
                            self.px(12),
                            0,
                        ),
                        &date(entry.modified),
                        muted,
                        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                    );
                    draw_text(
                        dc,
                        inset(
                            RECT {
                                left: boundaries[2],
                                right: boundaries[3],
                                ..rect
                            },
                            self.px(12),
                            0,
                        ),
                        &kind(entry),
                        muted,
                        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                    );
                    if !entry.is_dir {
                        draw_text(
                            dc,
                            inset(
                                RECT {
                                    left: boundaries[3],
                                    right: boundaries[4],
                                    ..rect
                                },
                                self.px(12),
                                0,
                            ),
                            &bytes(entry.size),
                            muted,
                            DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                        );
                    }
                } else if matches!(self.mode, 6 | 8) {
                    draw_text(
                        dc,
                        RECT {
                            left: icon.right + self.px(8),
                            top: rect.top + self.row / 2,
                            right: rect.right - self.px(8),
                            bottom: rect.bottom,
                        },
                        &format!(
                            "{}   {}",
                            kind(entry),
                            if entry.is_dir {
                                String::new()
                            } else {
                                bytes(entry.size)
                            }
                        ),
                        muted,
                        DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                }
            }
            if focused && self.cursor == Some(*index) {
                DrawFocusRect(dc, &inset(rect, self.px(3), self.px(2)));
            }
            hits.push((rect, format!("file:item:{index}")));
        }
        RestoreDC(dc, saved);
        DeleteDC(source);
        if self.limit > 0. {
            let height = self.content.bottom - self.content.top;
            let thumb_height = ((height as f64 * self.scroll_state().1) as i32)
                .max(self.px(28))
                .min(height);
            let top = self.content.top
                + ((height - thumb_height) as f64 * self.scroll / self.limit).round() as i32;
            self.thumb = RECT {
                left: body.right - self.px(8),
                top,
                right: body.right - self.px(3),
                bottom: top + thumb_height,
            };
            crate::paint::fill(
                dc,
                self.thumb,
                if dark { 0x777777 } else { 0x888888 },
                self.px(4),
            );
        }
        SelectObject(dc, old_font);
        hits
    }
}
fn inside(r: RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
fn inset(r: RECT, x: i32, y: i32) -> RECT {
    RECT {
        left: r.left + x,
        top: r.top + y,
        right: r.right - x,
        bottom: r.bottom - y,
    }
}
unsafe fn draw_text(dc: HDC, mut rect: RECT, value: &str, color: u32, flags: DRAW_TEXT_FORMAT) {
    if rect.right <= rect.left || rect.bottom <= rect.top || !RectVisible(dc, &rect).as_bool() {
        return;
    }
    SetTextColor(dc, COLORREF(color));
    DrawTextW(
        dc,
        &mut value.encode_utf16().collect::<Vec<_>>(),
        &mut rect,
        flags | DT_NOPREFIX,
    );
}
fn kind(e: &Entry) -> String {
    if e.is_dir {
        "Папка с файлами".into()
    } else {
        e.path
            .extension()
            .map(|s| format!("Файл {}", s.to_string_lossy().to_uppercase()))
            .unwrap_or_else(|| "Файл".into())
    }
}
fn bytes(n: u64) -> String {
    if n < 1024 {
        format!("{n} Б")
    } else if n < 1024 * 1024 {
        format!("{} КБ", n.div_ceil(1024))
    } else {
        format!("{:.1} МБ", n as f64 / 1048576.)
    }
}
fn date(value: u64) -> String {
    unsafe {
        let mut time = SYSTEMTIME::default();
        let file = FILETIME {
            dwLowDateTime: value as u32,
            dwHighDateTime: (value >> 32) as u32,
        };
        let mut local = FILETIME::default();
        if windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime(&file, &mut local).is_err()
            || FileTimeToSystemTime(&local, &mut time).is_err()
        {
            return String::new();
        }
        format!(
            "{:02}.{:02}.{} {:02}:{:02}",
            time.wDay, time.wMonth, time.wYear, time.wHour, time.wMinute
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typing_selects_prefixes_and_repeated_letters_cycle() {
        let entries: Vec<_> = ["Alpha", "Beta", "Bravo", "Тест", "Тихо"]
            .into_iter()
            .map(|name| Entry {
                path: name.into(),
                name: name.into(),
                is_dir: false,
                attributes: 0,
                size: 0,
                modified: 0,
            })
            .collect();
        let mut page = Page::default();
        page.count = entries.len();
        page.type_select('b', &entries);
        assert_eq!(page.cursor, Some(1));
        page.type_select('b', &entries);
        assert_eq!(page.cursor, Some(2));
        page.type_select('r', &entries);
        assert_eq!(page.cursor, Some(2));
        page.typed_at = None;
        page.type_select('Т', &entries);
        assert_eq!(page.cursor, Some(3));
        page.type_select('и', &entries);
        assert_eq!(page.cursor, Some(4));
    }
    #[test]
    fn viewport_work_is_bounded_for_a_million_rows_and_scroll_preserves_distance() {
        let mut page = Page::default();
        page.body = RECT {
            left: 0,
            top: 0,
            right: 1100,
            bottom: 700,
        };
        page.count = 1_000_000;
        page.layout();
        assert!(page.limit > 20_000_000.);
        for _ in 0..120 {
            page.wheel(-120, false);
        }
        assert_eq!(page.scroll, 8640.);
        page.scroll_to(100.);
        let last = page.item_rect(999_999).unwrap();
        assert!(last.bottom <= page.content.bottom + 1);
        assert!((page.scroll_state().0 - 100.).abs() < 0.001);
    }
    #[test]
    fn ctrl_shift_selection_and_keyboard_reveal_correct_items() {
        let mut page = Page::default();
        page.body = RECT {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 700,
        };
        page.count = 1000;
        page.layout();
        page.click(Some(4), false, false, 1000);
        page.click(Some(8), false, true, 1000);
        assert_eq!(page.selected.len(), 5);
        page.click(Some(6), true, false, 1000);
        assert!(!page.selected.contains(&6));
        page.key(VK_END.0, false, false, 1000);
        assert_eq!(page.cursor, Some(999));
        assert_eq!(page.selected.len(), 1);
        let rect = page.item_rect(999).unwrap();
        assert!(rect.bottom <= page.content.bottom);
    }
}
