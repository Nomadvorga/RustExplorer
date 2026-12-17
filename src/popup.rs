use std::{cell::Cell, mem::size_of, time::Instant};
use windows::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

#[derive(Default)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub icon: String,
    pub hint: String,
    pub submenu: bool,
    pub image: crate::sidebar::Icon,
    pub children: Vec<Row>,
    pub checked: bool,
    pub disabled: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Style {
    Context,
    Folders,
    New,
    Sort,
    Filter,
    View,
    More,
}

struct Item<'a> {
    row: &'a Row,
    rect: RECT,
}

// The window borrows this state only for the duration of show. Win32 can
// re-enter the window procedure, so callbacks share immutable layout data.
struct Menu<'a> {
    items: Vec<Item<'a>>,
    strip: usize,
    strip_first: bool,
    slide: Cell<Option<Slide>>,
    hidden: Cell<i32>,
    lines: Vec<i32>,
    dpi: i32,
    width: i32,
    height: i32,
    dark: bool,
    hot: Cell<Option<usize>>,
    keyboard: Cell<bool>,
    accent: u32,
    pressed: Cell<Option<usize>>,
    chosen: Cell<Option<usize>>,
    done: Cell<bool>,
    style: Style,
    renderer: std::cell::RefCell<Option<crate::labels::Renderer>>,
    first: Cell<usize>,
    page: usize,
    wheel: Cell<i32>,
}

#[derive(Clone, Copy)]
struct Slide {
    start: Instant,
    x: i32,
    y: i32,
    upwards: bool,
}

impl Style {
    // Visible displacement of the bottom edge, sampled from Explorer at 96 DPI.
    // Scale by the actual menu height, interpolate by time rather than frame count.
    fn displacement(self, ms: f32, height: i32) -> i32 {
        let (reference, samples): (f32, &[(u16, u16)]) = match self {
            Self::Folders => (
                164.,
                &[
                    (0, 39),
                    (27, 27),
                    (60, 17),
                    (90, 11),
                    (120, 7),
                    (153, 3),
                    (183, 1),
                    (216, 0),
                ],
            ),
            Self::New => (
                284.,
                &[
                    (0, 93),
                    (17, 72),
                    (47, 48),
                    (75, 31),
                    (106, 20),
                    (136, 12),
                    (168, 7),
                    (200, 3),
                    (229, 1),
                    (242, 0),
                ],
            ),
            Self::Sort => (
                234.,
                &[
                    (0, 64),
                    (28, 44),
                    (62, 28),
                    (91, 18),
                    (120, 11),
                    (155, 6),
                    (181, 3),
                    (214, 1),
                    (228, 0),
                ],
            ),
            Self::Filter => (
                228.,
                &[
                    (0, 67),
                    (15, 53),
                    (32, 42),
                    (45, 35),
                    (62, 28),
                    (78, 22),
                    (96, 17),
                    (109, 15),
                    (126, 10),
                    (143, 7),
                    (160, 5),
                    (176, 3),
                    (190, 2),
                    (206, 1),
                    (239, 0),
                ],
            ),
            Self::View => (
                362.,
                &[
                    (0, 90),
                    (30, 60),
                    (61, 39),
                    (90, 25),
                    (120, 15),
                    (150, 8),
                    (181, 4),
                    (215, 1),
                    (227, 0),
                ],
            ),
            Self::More => (
                259.,
                &[
                    (0, 133),
                    (17, 105),
                    (34, 84),
                    (65, 55),
                    (95, 35),
                    (124, 21),
                    (158, 10),
                    (187, 4),
                    (217, 1),
                    (234, 0),
                ],
            ),
            Self::Context => {
                return if ms >= 200. {
                    0
                } else {
                    (12. * (1. - ms / 200.).max(0.).powi(3)).round().max(1.) as i32
                };
            }
        };
        for pair in samples.windows(2) {
            let [(t0, d0), (t1, d1)] = [pair[0], pair[1]];
            if ms < t1 as f32 {
                let t = (ms - t0 as f32) / (t1 - t0) as f32;
                let distance = d0 as f32 * (1. - t) + d1 as f32 * t;
                return (distance * height as f32 / reference).round().max(1.) as i32;
            }
        }
        0
    }
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

impl<'a> Menu<'a> {
    fn layout(
        rows: &'a [Row],
        bottom: &'a [Row],
        dark: bool,
        dpi: i32,
        available_below: i32,
        style: Style,
    ) -> Self {
        let px = |v: i32| (v * dpi + 48) / 96;
        let width = match style {
            Style::New => 207,
            Style::Sort => 195,
            Style::Filter => 168,
            Style::View => 212,
            Style::More => {
                if rows
                    .iter()
                    .any(|r| matches!(r.id.as_str(), "pin" | "unpin"))
                {
                    304
                } else {
                    196
                }
            }
            _ if bottom.is_empty() => 375,
            _ => 416,
        };
        let compact_separators = matches!(style, Style::Sort | Style::View);
        let pad =
            if compact_separators || matches!(style, Style::New | Style::Folders | Style::Filter) {
                2
            } else {
                4
            };
        let row_height = |row: &Row| {
            if (style == Style::More && row.submenu)
                || (style == Style::Context && row.id == "more")
            {
                40
            } else {
                32
            }
        };
        let mut items = Vec::new();
        let mut lines = Vec::new();
        let body_height: i32 = rows
            .iter()
            .map(|row| {
                if row.title.is_empty() {
                    9
                } else {
                    row_height(row)
                }
            })
            .sum();
        let strip_height = if style == Style::Context { 58 } else { 59 };
        let body_top = strip_height + 5;
        let strip_first = !bottom.is_empty() && px(body_height + body_top + pad) <= available_below;
        let mut y = if strip_first { body_top } else { pad };
        for row in rows {
            if row.title.is_empty() {
                lines.push(px(y + if compact_separators { 1 } else { 4 }));
                y += if compact_separators { 3 } else { 9 };
            } else {
                items.push(Item {
                    row,
                    rect: rect(px(pad), px(y), px(width - pad), px(y + row_height(row))),
                });
                y += row_height(row);
                if style == Style::More && row.submenu {
                    lines.push(px(y - 4));
                    y += 1;
                }
            }
        }
        let strip = items.len();
        if !bottom.is_empty() {
            lines.push(px(if strip_first { strip_height } else { y + 4 }));
            let top = if strip_first { 0 } else { y + 5 };
            let n = bottom.len() as i32;
            let cell = ((width - 8) / n).min(if style == Style::Context { 65 } else { 66 });
            let mut x = if style == Style::Context { 0 } else { 1 };
            for row in bottom {
                if !row.title.is_empty() {
                    items.push(Item {
                        row,
                        rect: rect(px(x), px(top), px(x + cell), px(top + strip_height)),
                    });
                }
                x += cell;
            }
            if !strip_first {
                y += if style == Style::Context {
                    5 + strip_height
                } else {
                    60
                };
            }
        }
        Self {
            page: items.len(),
            first: Cell::new(0),
            style,
            renderer: std::cell::RefCell::new(unsafe { crate::labels::Renderer::new().ok() }),
            wheel: Cell::new(0),
            items,
            strip,
            strip_first,
            slide: Cell::new(None),
            hidden: Cell::new(0),
            lines,
            dpi,
            width: px(width),
            height: px(y + pad),
            dark,
            hot: Cell::new(None),
            keyboard: Cell::new(false),
            accent: crate::with(|a| a.accent).unwrap_or(if dark { 0xffc24c } else { 0x9e6400 }),
            pressed: Cell::new(None),
            chosen: Cell::new(None),
            done: Cell::new(false),
        }
    }

    fn visible(&self) -> std::ops::Range<usize> {
        let start = self.first.get();
        start..start + self.page
    }

    fn scroll(&self, delta: i32) {
        self.first.set(
            self.first
                .get()
                .saturating_add_signed(delta as isize)
                .min(self.items.len() - self.page),
        );
        self.pressed.set(None);
        self.hot.set(None);
    }

    fn offsets(&self) -> (i32, i32) {
        let hidden = self.hidden.get();
        if self.slide.get().is_some_and(|slide| slide.upwards) {
            (hidden, 0)
        } else {
            (0, hidden)
        }
    }

    unsafe fn advance(&self, h: HWND) {
        let Some(slide) = self.slide.get() else {
            return;
        };
        let ms = slide.start.elapsed().as_secs_f32() * 1000.;
        let hidden = self.style.displacement(ms, self.height);
        if hidden == 0 {
            self.slide.set(None);
            let _ = KillTimer(Some(h), 2);
        }
        if self.hidden.replace(hidden) != hidden {
            let _ = SetWindowPos(
                h,
                None,
                slide.x,
                slide.y + self.offsets().0,
                self.width,
                self.height - hidden,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOCOPYBITS,
            );
            let _ = InvalidateRect(Some(h), None, false);
        }
    }

    fn hit_item(&self, l: LPARAM) -> Option<usize> {
        let x = l.0 as i16 as i32;
        let y = (l.0 >> 16) as i16 as i32;
        if !(0..self.height - self.hidden.get()).contains(&y) {
            return None;
        }
        let y = y + self.offsets().1;
        self.visible().find(|&i| {
            let r = self.items[i - self.first.get()].rect;
            x >= r.left && x < r.right && y >= r.top && y < r.bottom
        })
    }

    fn enabled(&self, index: usize) -> bool {
        self.items.get(index).is_some_and(|item| !item.row.disabled)
    }

    fn hit(&self, l: LPARAM) -> Option<usize> {
        self.hit_item(l).filter(|&i| self.enabled(i))
    }

    // Body indices precede strip indices even when the strip is painted first.
    // Search each candidate at most once, including an entirely disabled menu.
    fn find_enabled(
        &self,
        start: usize,
        forward: bool,
        range: std::ops::Range<usize>,
    ) -> Option<usize> {
        if !range.contains(&start) {
            return None;
        }
        if forward {
            (start..range.end)
                .chain(range.start..start)
                .find(|&i| self.enabled(i))
        } else {
            (range.start..=start)
                .rev()
                .chain((start + 1..range.end).rev())
                .find(|&i| self.enabled(i))
        }
    }

    fn edge(&self, first: bool) -> Option<usize> {
        let n = self.items.len();
        let start = if first {
            if self.strip_first && self.strip < n {
                self.strip
            } else {
                0
            }
        } else if self.strip_first && self.strip > 0 {
            self.strip - 1
        } else {
            n.checked_sub(1)?
        };
        self.find_enabled(start, first, 0..n)
    }

    fn choose(&self, index: usize) {
        if self.enabled(index) {
            self.chosen.set(Some(index));
            self.done.set(true);
        }
    }

    fn key(&self, key: VIRTUAL_KEY) {
        let n = self.items.len();
        let current = self.hot.get().filter(|&i| self.enabled(i));
        self.hot.set(current);
        let next = match key {
            VK_PRIOR if self.page < n => {
                let start = current
                    .unwrap_or(self.first.get())
                    .saturating_sub(self.page);
                (0..=start)
                    .rev()
                    .chain(start + 1..n)
                    .find(|&i| self.enabled(i))
            }
            VK_NEXT if self.page < n => {
                let start = (current.unwrap_or(self.first.get()) + self.page).min(n - 1);
                (start..n)
                    .chain((0..start).rev())
                    .find(|&i| self.enabled(i))
            }
            VK_ESCAPE | VK_MENU | VK_F10 => {
                self.done.set(true);
                return;
            }
            VK_RETURN | VK_SPACE => {
                if let Some(i) = current {
                    self.choose(i);
                }
                return;
            }
            VK_HOME => self.edge(true),
            VK_END => self.edge(false),
            VK_TAB | VK_DOWN => current.map_or_else(
                || self.edge(true),
                |i| {
                    let start = if key == VK_DOWN && i >= self.strip {
                        0
                    } else {
                        (i + 1) % n
                    };
                    self.find_enabled(start, true, 0..n)
                },
            ),
            VK_UP => current.map_or_else(
                || self.edge(false),
                |i| {
                    self.find_enabled(
                        i.min(self.strip).checked_sub(1).unwrap_or(n - 1),
                        false,
                        0..n,
                    )
                },
            ),
            VK_LEFT | VK_RIGHT => {
                let Some(i) = current else { return };
                if i < self.strip {
                    if key == VK_RIGHT && self.items[i].row.submenu {
                        self.choose(i);
                    } else if key == VK_LEFT {
                        self.done.set(true);
                    }
                    return;
                }
                let count = n - self.strip;
                let start = self.strip
                    + (i - self.strip + if key == VK_RIGHT { 1 } else { count - 1 }) % count;
                self.find_enabled(start, key == VK_RIGHT, self.strip..n)
            }
            _ => return,
        };
        let Some(next) = next else { return };
        if next < self.first.get() {
            self.first.set(next);
        } else if next >= self.first.get() + self.page {
            self.first.set(next + 1 - self.page);
        }
        self.hot.set(Some(next));
        self.keyboard.set(true);
    }

    unsafe fn paint(&self, dest: HDC) {
        let (w, h) = (self.width, self.height);
        let px = |v: i32| (v * self.dpi + 48) / 96;
        let dc = CreateCompatibleDC(Some(dest));
        let bitmap = CreateCompatibleBitmap(dest, w, h);
        let old_bitmap = SelectObject(dc, bitmap.into());
        let (bg, fg, muted, divider, hover, down, accent) = if self.dark {
            (
                0x2b2b2b, 0xffffff, 0xc8c8c8, 0x414141, 0x393939, 0x343434, 0xffd660,
            )
        } else {
            (
                0xf9f9f9, 0x191919, 0x595959, 0xe3e3e3, 0xeeeeee, 0xe7e7e7, 0x9e6400,
            )
        };
        let command = self.style != Style::Context;
        let (bg, divider) = if command && self.dark {
            if self.style == Style::More {
                (0x2e2e2e, 0x3f3f3f)
            } else {
                (0x2c2c2c, 0x3d3d3d)
            }
        } else {
            (bg, divider)
        };
        let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
        let old_brush = SelectObject(dc, brush.into());
        let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
        SetDCBrushColor(dc, COLORREF(bg));
        FillRect(dc, &rect(0, 0, w, h), brush);
        SetDCBrushColor(dc, COLORREF(divider));
        for &y in &self.lines {
            let inset = if command { 0 } else { px(4) };
            FillRect(dc, &rect(inset, y, w - inset, y + px(1)), brush);
        }
        let font = |size, glyph| {
            CreateFontW(
                -px(size),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                if glyph {
                    w!("Segoe Fluent Icons")
                } else {
                    w!("Segoe UI")
                },
            )
        };
        let title = font(14, false);
        let small = font(12, false);
        let icon = font(16, true);
        let action = font(16, true);
        let arrow = font(10, true);
        let old_font = SelectObject(dc, title.into());
        SetBkMode(dc, TRANSPARENT);
        let mut buf = Vec::with_capacity(64);
        let mut text = |s: &str, f: HFONT, color, mut r: RECT, align| {
            if s.is_empty() {
                return;
            }
            buf.clear();
            buf.extend(s.encode_utf16());
            SelectObject(dc, f.into());
            SetTextColor(dc, COLORREF(color));
            DrawTextW(
                dc,
                &mut buf,
                &mut r,
                DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align,
            );
        };
        let mut labels = Vec::new();
        let mut icons = Vec::new();
        for i in self.visible() {
            let item = &self.items[i];
            let row = item.row;
            let disabled = if self.dark { 0x8f8f8f } else { 0xa0a0a0 };
            let fg = if row.disabled { disabled } else { fg };
            let muted = if row.disabled { disabled } else { muted };
            let symbol = |icon: crate::labels::CommandIcon<'a>| {
                if row.disabled {
                    icon.muted(disabled)
                } else {
                    icon
                }
            };
            let r = self.items[i - self.first.get()].rect;
            if !row.disabled
                && self.hot.get() == Some(i)
                && self.keyboard.get()
                && (command || i < self.strip)
            {
                let inset = if self.style == Style::More { 3 } else { 0 };
                let outset = if self.style == Style::More { px(3) } else { 0 };
                for (n, c) in [
                    (0, fg),
                    (2, if self.dark { 0x0d0d0d } else { 0xffffff }),
                    (3, bg),
                ] {
                    SetDCBrushColor(dc, COLORREF(c));
                    let x = px(inset + n);
                    let y = px(n) - outset;
                    let d = px(12 - 2 * n);
                    let _ = RoundRect(dc, x, r.top + y, w - x + 1, r.bottom - y + 1, d, d);
                }
            } else if !row.disabled && self.hot.get() == Some(i) {
                SetDCBrushColor(
                    dc,
                    COLORREF(if self.pressed.get() == Some(i) {
                        down
                    } else {
                        hover
                    }),
                );
                let _ = RoundRect(dc, r.left, r.top, r.right + 1, r.bottom + 1, px(8), px(8));
            }
            if i >= self.strip {
                if i > self.strip {
                    SetDCBrushColor(dc, COLORREF(divider));
                    FillRect(
                        dc,
                        &rect(r.left, r.top + px(12), r.left + 1, r.bottom - px(11)),
                        brush,
                    );
                }
                if !command {
                    let center = (r.left + r.right) / 2;
                    let bounds = rect(
                        center - px(8),
                        r.top + px(9),
                        center + px(8),
                        r.top + px(25),
                    );
                    if !row.image.0.is_invalid() {
                        paint_image(dc, row.image.0, bounds, row.disabled, disabled);
                    } else if let Some(icon) = crate::labels::CommandIcon::flyout(
                        &row.id,
                        &row.icon,
                        bounds,
                        self.dark,
                        self.accent,
                    ) {
                        icons.push(symbol(icon));
                    } else {
                        labels.push(
                            crate::labels::Label::new(bounds, &row.icon, fg, px(16), false)
                                .symbol(),
                        );
                    }
                    labels.push(
                        crate::labels::Label::new(
                            rect(r.left, r.top + px(30), r.right, r.bottom - px(3)),
                            &row.title,
                            fg,
                            px(13),
                            false,
                        )
                        .centered(),
                    );
                } else {
                    text(
                        &row.icon,
                        action,
                        fg,
                        RECT {
                            bottom: r.top + px(35),
                            ..r
                        },
                        DT_CENTER,
                    );
                    text(
                        &row.title,
                        small,
                        fg,
                        RECT {
                            top: r.top + px(30),
                            bottom: r.bottom - px(3),
                            ..r
                        },
                        DT_CENTER,
                    );
                }
            } else {
                let col = |x, end| rect(x, r.top, end, r.bottom);
                let hint = w - px(83);
                let edge = w - px(if row.submenu {
                    34
                } else if self.style == Style::More {
                    6
                } else {
                    12
                });
                let color = if row.disabled {
                    disabled
                } else if row.submenu || row.id == "open" {
                    accent
                } else {
                    fg
                };
                let image = &row.image;
                let gutter = match self.style {
                    Style::View => 43,
                    Style::More if row.submenu => 14,
                    Style::More => 12,
                    _ => 15,
                };
                let mid = (r.top + r.bottom) / 2
                    - if self.style == Style::More && row.submenu {
                        px(4)
                    } else {
                        0
                    };
                if row.checked {
                    icons.push(crate::labels::CommandIcon::radio(
                        rect(px(13), mid - px(8), px(29), mid + px(8)),
                        if row.disabled {
                            disabled
                        } else if self.style == Style::Filter && self.dark {
                            0xcfcfcf
                        } else {
                            muted
                        },
                    ));
                }
                let bounds = rect(px(gutter), mid - px(8), px(gutter + 16), mid + px(8));
                if let Some(icon) = image
                    .0
                    .is_invalid()
                    .then(|| {
                        crate::labels::CommandIcon::flyout(
                            &row.id,
                            &row.icon,
                            bounds,
                            self.dark,
                            self.accent,
                        )
                    })
                    .flatten()
                {
                    icons.push(symbol(icon));
                } else if image.0.is_invalid() && !command {
                    labels.push(
                        crate::labels::Label::new(bounds, &row.icon, color, px(16), false).symbol(),
                    );
                } else if image.0.is_invalid() {
                    text(
                        &row.icon,
                        icon,
                        color,
                        col(px(gutter), px(gutter + 23)),
                        DT_LEFT,
                    );
                } else {
                    let top = (r.top + r.bottom) / 2 - px(8);
                    paint_image(
                        dc,
                        image.0,
                        rect(px(gutter), top, px(gutter + 16), top + px(16)),
                        row.disabled,
                        disabled,
                    );
                }
                {
                    let start = match self.style {
                        Style::Folders => 15,
                        Style::View => 71,
                        Style::More if row.submenu => 40,
                        Style::More => 38,
                        _ => 43,
                    };
                    let offset = px(if self.style == Style::More {
                        if row.submenu {
                            6
                        } else {
                            2
                        }
                    } else if command {
                        1
                    } else {
                        0
                    });
                    let text_edge = if !command && !row.hint.is_empty() {
                        hint - px(6)
                    } else {
                        edge
                    };
                    let label = crate::labels::Label::new(
                        rect(px(start), r.top - offset, text_edge, r.bottom - offset),
                        &row.title,
                        fg,
                        px(14),
                        false,
                    );
                    labels.push(if self.style == Style::Filter {
                        label.home(255)
                    } else {
                        label
                    });
                }
                if !command {
                    labels.push(crate::labels::Label::new(
                        col(hint, edge),
                        &row.hint,
                        muted,
                        px(12),
                        false,
                    ));
                } else {
                    text(&row.hint, small, muted, col(hint, edge), DT_LEFT);
                }
                if row.submenu {
                    text(
                        "\u{e76c}",
                        arrow,
                        muted,
                        col(w - px(27), w - px(6)),
                        DT_LEFT,
                    );
                }
            }
        }
        if !labels.is_empty() {
            crate::labels::draw(
                &mut self.renderer.borrow_mut(),
                dc,
                rect(0, 0, w, h),
                &labels,
                &icons,
            );
        }
        if self.page < self.items.len() {
            let track = h - px(8);
            let thumb = (track as i64 * self.page as i64 / self.items.len() as i64)
                .max(px(12) as i64) as i32;
            let top = px(4)
                + ((track - thumb) as i64 * self.first.get() as i64
                    / (self.items.len() - self.page) as i64) as i32;
            SetDCBrushColor(dc, COLORREF(muted));
            FillRect(dc, &rect(w - px(5), top, w - px(3), top + thumb), brush);
        }
        let _ = BitBlt(
            dest,
            0,
            0,
            w,
            h - self.hidden.get(),
            Some(dc),
            0,
            self.offsets().1,
            SRCCOPY,
        );
        SelectObject(dc, old_font);
        SelectObject(dc, old_pen);
        SelectObject(dc, old_brush);
        SelectObject(dc, old_bitmap);
        for f in [title, small, icon, action, arrow] {
            let _ = DeleteObject(f.into());
        }
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
    }
}

unsafe fn paint_image(dc: HDC, icon: HICON, bounds: RECT, disabled: bool, muted: u32) {
    let width = bounds.right - bounds.left;
    let height = bounds.bottom - bounds.top;
    if disabled {
        SetDCBrushColor(dc, COLORREF(muted));
        let _ = DrawStateW(
            dc,
            Some(HBRUSH(GetStockObject(DC_BRUSH).0)),
            None,
            LPARAM(icon.0 as isize),
            WPARAM(0),
            bounds.left,
            bounds.top,
            width,
            height,
            DST_ICON | DSS_MONO,
        );
    } else {
        let _ = DrawIconEx(
            dc,
            bounds.left,
            bounds.top,
            icon,
            width,
            height,
            0,
            None,
            DI_NORMAL,
        );
    }
}

unsafe extern "system" fn window(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Menu<'_>;
    let Some(menu) = ptr.as_ref() else {
        return DefWindowProcW(h, msg, w, l);
    };
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMER if w.0 == 2 => menu.advance(h),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            menu.paint(dc);
            let _ = EndPaint(h, &ps);
        }
        WM_MOUSEMOVE => {
            let hit = menu.hit(l);
            let keyboard = menu.keyboard.replace(false);
            if menu.hot.replace(hit) != hit || keyboard {
                let _ = InvalidateRect(Some(h), None, false);
            }
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            menu.keyboard.set(false);
            let hit = menu.hit(l);
            menu.hot.set(hit);
            menu.pressed.set(hit);
            let _ = InvalidateRect(Some(h), None, false);
            let x = l.0 as i16 as i32;
            let y = (l.0 >> 16) as i16 as i32;
            if x < 0 || y < 0 || x >= menu.width || y >= menu.height - menu.hidden.get() {
                menu.done.set(true);
            }
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            if let Some(i) = menu.pressed.take() {
                if menu.hit(l) == Some(i) {
                    menu.choose(i);
                }
                let _ = InvalidateRect(Some(h), None, false);
            }
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
            return DefWindowProcW(h, msg, w, l);
        }
        WM_ACTIVATEAPP if w.0 != 0 => return DefWindowProcW(h, msg, w, l),
        WM_ACTIVATEAPP | WM_CANCELMODE | WM_CAPTURECHANGED | WM_CLOSE | WM_DESTROY
        | WM_DPICHANGED | WM_MBUTTONDOWN => {
            // A synchronous cancellation can arrive inside GetMessageW.
            if !menu.done.replace(true) {
                let _ = PostMessageW(None, WM_NULL, WPARAM(0), LPARAM(0));
            }
        }
        _ => return DefWindowProcW(h, msg, w, l),
    }
    LRESULT(0)
}

// Keep the callback's pointer stable even when moving a submenu into an Option.
struct Panel<'a> {
    h: HWND,
    menu: Box<Menu<'a>>,
    x: i32,
    y: i32,
}

impl Drop for Panel<'_> {
    fn drop(&mut self) {
        unsafe {
            if GetWindowLongPtrW(self.h, GWLP_USERDATA) == std::ptr::from_ref(&*self.menu) as isize
            {
                SetWindowLongPtrW(self.h, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.h);
            }
        }
    }
}

impl<'a> Panel<'a> {
    unsafe fn open(
        owner: HWND,
        menu: Menu<'a>,
        x: i32,
        y: i32,
        direction: Option<bool>,
    ) -> Option<Self> {
        let menu = Box::new(menu);
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            if menu.style == Style::Context {
                w!("RustExplorer.ContextPopup")
            } else {
                w!("RustExplorer.ActionPopup")
            },
            w!(""),
            WS_POPUP,
            x,
            y,
            menu.width,
            menu.height,
            Some(owner),
            None,
            Some(HINSTANCE(GetModuleHandleW(None).ok()?.0)),
            None,
        )
        .ok()?;
        SetWindowLongPtrW(h, GWLP_USERDATA, std::ptr::from_ref(&*menu) as isize);
        let attr =
            |key, value: i32| DwmSetWindowAttribute(h, key, (&value as *const i32).cast(), 4);
        let _ = attr(DWMWA_USE_IMMERSIVE_DARK_MODE, menu.dark as i32);
        let _ = attr(
            DWMWA_BORDER_COLOR,
            if menu.dark { 0x464646 } else { 0xdcdcdc },
        );
        if attr(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0).is_err() {
            let d = 16 * menu.dpi / 96;
            let region = CreateRoundRectRgn(0, 0, menu.width + 1, menu.height + 1, d, d);
            if SetWindowRgn(h, Some(region), false) == 0 {
                let _ = DeleteObject(region.into());
            }
        }
        if let Some(upwards) = direction {
            if crate::animations_enabled() && SetTimer(Some(h), 2, 15, None) != 0 {
                menu.slide.set(Some(Slide {
                    start: Instant::now(),
                    x,
                    y,
                    upwards,
                }));
                menu.advance(h);
            }
        }
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(h);
        Some(Self { h, menu, x, y })
    }

    unsafe fn submenu(&self, index: usize, work: RECT, keyboard: bool) -> Option<Self> {
        let item = self.menu.items.get(index)?;
        if item.row.disabled || !self.menu.visible().contains(&index) {
            return None;
        }
        let rows = &item.row.children;
        if rows.is_empty() {
            return None;
        }
        let style = match item.row.id.as_str() {
            "view" => Style::View,
            "group" | "extra" | "show" => Style::Sort,
            _ => Style::Context,
        };
        let mut menu = Menu::layout(rows, &[], self.menu.dark, self.menu.dpi, i32::MAX, style);
        if menu.items.is_empty() {
            return None;
        }
        let px = |v: i32| (v * menu.dpi + 48) / 96;
        let inset = px(4);
        if style == Style::Context {
            menu.width = px(378);
            let shift = px(4) - px(2);
            menu.height -= 2 * shift;
            for item in &mut menu.items {
                item.rect.top -= shift;
                item.rect.bottom -= shift;
            }
            for line in &mut menu.lines {
                *line -= shift;
            }
        }
        let dc = GetDC(Some(self.h));
        if !dc.is_invalid() {
            let font = crate::paint::font(px(14), false, false);
            let old = SelectObject(dc, font.into());
            for row in rows {
                let mut size = SIZE::default();
                let title = row.title.encode_utf16().collect::<Vec<_>>();
                if GetTextExtentPoint32W(dc, &title, &mut size).as_bool() {
                    let tail = if !row.hint.is_empty() {
                        89
                    } else if row.submenu {
                        34
                    } else {
                        12
                    };
                    menu.width = menu.width.max(px(43) + size.cx + px(tail + 4));
                }
            }
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
            ReleaseDC(Some(self.h), dc);
        }
        let right = self.x + self.menu.width - if style == Style::Context { 0 } else { inset };
        let space_right = work.right - right;
        let space_left = self.x + inset - work.left;
        menu.width = menu.width.min(
            space_left
                .max(space_right)
                .max(px(180))
                .min(work.right - work.left),
        );
        for item in &mut menu.items {
            item.rect.right = menu.width - inset;
        }
        let x = if menu.width <= space_right || space_right >= space_left {
            right
        } else {
            self.x - menu.width + inset
        };
        let x = x.clamp(work.left, (work.right - menu.width).max(work.left));
        let (window_offset, content_offset) = self.menu.offsets();
        let y = (self.y + window_offset + self.menu.items[index - self.menu.first.get()].rect.top
            - content_offset
            - if style == Style::Context { 0 } else { inset })
        .clamp(work.top, (work.bottom - menu.height).max(work.top));
        if keyboard {
            menu.key(VK_HOME);
        }
        Self::open(self.h, menu, x, y, Some(false))
    }

    fn choice(&self) -> Option<String> {
        self.menu
            .chosen
            .get()
            .filter(|&i| self.menu.enabled(i))
            .map(|i| self.menu.items[i].row.id.clone())
    }
}

/// Call on the owner's UI thread with a screen-space anchor.
pub unsafe fn show(
    owner: HWND,
    screen: POINT,
    rows: &[Row],
    bottom: &[Row],
    dark: bool,
) -> Option<String> {
    show_at(owner, screen, rows, bottom, dark, Style::Context)
}

pub unsafe fn folders(owner: HWND, screen: POINT, rows: &[Row], dark: bool) -> Option<String> {
    show_at(owner, screen, rows, &[], dark, Style::Folders)
}

pub unsafe fn toolbar(
    owner: HWND,
    screen: POINT,
    rows: &[Row],
    dark: bool,
    style: Style,
) -> Option<String> {
    show_at(owner, screen, rows, &[], dark, style)
}

unsafe fn show_at(
    owner: HWND,
    screen: POINT,
    rows: &[Row],
    bottom: &[Row],
    dark: bool,
    style: Style,
) -> Option<String> {
    let monitor = MonitorFromPoint(screen, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(monitor, &mut info).as_bool() {
        return None;
    }
    let (mut dpi, mut dy) = (0, 0);
    if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy).is_err() {
        dpi = GetDpiForWindow(owner);
    }
    let mut menu = Menu::layout(
        rows,
        bottom,
        dark,
        dpi.max(96) as i32,
        info.rcWork.bottom - screen.y,
        style,
    );
    if menu.items.is_empty() {
        return None;
    }
    let work = info.rcWork;
    if matches!(style, Style::Folders | Style::New) {
        let px = |v: i32| (v * menu.dpi + 48) / 96;
        let room = (work.bottom - screen.y).max(screen.y - work.top - px(32));
        menu.page = menu
            .items
            .len()
            .min(((room - px(4)) / px(32)).clamp(1, 16) as usize);
        menu.height = px(4 + 32 * menu.page as i32);
        if let Some(renderer) = menu.renderer.borrow_mut().as_mut() {
            let padding = if style == Style::Folders {
                menu.width = px(48);
                px(30)
            } else {
                px(55)
            };
            for row in rows {
                if let Ok(width) = renderer.width(&row.title, px(14)) {
                    menu.width = menu.width.max(width.ceil() as i32 + padding);
                }
            }
        }
        menu.width = menu.width.min(work.right - work.left);
        let inset = px(if menu.page < menu.items.len() { 6 } else { 2 });
        for item in &mut menu.items {
            item.rect.right = menu.width - inset;
        }
    }
    let place = |p: i32, size: i32, low: i32, high: i32| {
        let start = if p + size > high { p - size } else { p };
        start.clamp(low, (high - size).max(low))
    };
    let instance = HINSTANCE(GetModuleHandleW(None).ok()?.0);
    for (class, class_style) in [
        (w!("RustExplorer.ContextPopup"), WNDCLASS_STYLES::default()),
        (w!("RustExplorer.ActionPopup"), CS_DROPSHADOW),
    ] {
        RegisterClassW(&WNDCLASSW {
            style: class_style,
            lpfnWndProc: Some(window),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW).ok()?,
            lpszClassName: class,
            ..Default::default()
        });
    }
    let px = |v: i32| (v * menu.dpi + 48) / 96;
    let x = match style {
        Style::New => screen.x - px(3),
        Style::Sort => screen.x + px(61) - menu.width / 2,
        Style::Filter => screen.x - menu.width / 2,
        Style::View => screen.x + px(62) - menu.width / 2,
        Style::More => screen.x + px(45) - menu.width,
        _ => place(screen.x, menu.width, work.left, work.right),
    }
    .clamp(work.left, (work.right - menu.width).max(work.left));
    let offset = match style {
        Style::Sort | Style::View | Style::Filter => 11,
        Style::New => 11,
        Style::More => 7,
        Style::Folders => 2,
        _ => 0,
    };
    let y = if style != Style::Context && screen.y + px(offset) + menu.height > work.bottom {
        (screen.y - (menu.dpi * 32 + 48) / 96 - menu.height).max(work.top)
    } else {
        place(screen.y + px(offset), menu.height, work.top, work.bottom)
    };
    // Keep focus in the originating Explorer control and route menu keys here.
    let focus = GetFocus();
    let mut delay = 400u32;
    let _ = SystemParametersInfoW(
        SPI_GETMENUSHOWDELAY,
        0,
        Some(std::ptr::from_mut(&mut delay).cast()),
        Default::default(),
    );
    let pointer_tolerance = px(2);
    let root = Panel::open(
        owner,
        menu,
        x,
        y,
        (style != Style::Context).then_some(y < screen.y),
    )?;
    let h = root.h;
    let mut stack = vec![root];
    let mut pending: Option<(usize, usize)> = None;
    let mut choice = None;
    let mut keyboard_pointer: Option<POINT> = None;
    SetCapture(h);
    let mut msg = MSG::default();
    while GetCapture() == h && GetFocus() == focus {
        match GetMessageW(&mut msg, None, 0, 0).0 {
            -1 => break,
            0 => {
                PostQuitMessage(msg.wParam.0 as i32);
                break;
            }
            _ => {}
        }
        if stack.iter().any(|p| p.menu.done.get()) || GetFocus() != focus {
            break;
        }
        if msg.hwnd == h && msg.message == WM_TIMER && msg.wParam.0 == 1 {
            KillTimer(Some(h), 1);
            if let Some((level, index)) = pending.take() {
                if stack.len() == level + 1 && stack[level].menu.hot.get() == Some(index) {
                    if let Some(panel) = stack[level].submenu(index, work, false) {
                        stack.push(panel);
                    }
                }
            }
            continue;
        }
        let current = stack.last().unwrap();
        let menu = &current.menu;
        if msg.message == WM_MOUSEMOVE && menu.keyboard.get() {
            // Showing, painting or resizing a window can post WM_MOUSEMOVE
            // without deliberate pointer input. Keep the keyboard selection
            // until the pointer moves beyond a small, DPI-scaled tolerance.
            let mut pointer = POINT::default();
            if GetCursorPos(&mut pointer).is_ok()
                && keyboard_pointer.is_some_and(|point| {
                    (pointer.x - point.x).abs() <= pointer_tolerance
                        && (pointer.y - point.y).abs() <= pointer_tolerance
                })
            {
                continue;
            }
        }
        if matches!(msg.message, WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
            keyboard_pointer = None;
        }
        if menu.page < menu.items.len() && msg.message == WM_MOUSEWHEEL {
            let delta = menu.wheel.get() + (msg.wParam.0 >> 16) as i16 as i32;
            menu.wheel.set(delta % 120);
            if delta.abs() >= 120 {
                let mut lines = 3u32;
                let _ = SystemParametersInfoW(
                    SPI_GETWHEELSCROLLLINES,
                    0,
                    Some(std::ptr::from_mut(&mut lines).cast()),
                    Default::default(),
                );
                menu.scroll(-(delta / 120) * lines.min(menu.page as u32) as i32);
                let _ = InvalidateRect(Some(current.h), None, false);
            }
            continue;
        }
        if msg.message == WM_KEYDOWN {
            let mut pointer = POINT::default();
            keyboard_pointer = GetCursorPos(&mut pointer).ok().map(|_| pointer);
            KillTimer(Some(h), 1);
            pending = None;
            let key = VIRTUAL_KEY(msg.wParam.0 as u16);
            if stack.len() > 1 && matches!(key, VK_ESCAPE | VK_LEFT) {
                stack.pop();
                continue;
            }
            menu.key(key);
            let _ = InvalidateRect(Some(current.h), None, false);
        } else {
            // Capture stays with the parent, including while crossing onto the child.
            if matches!(
                msg.message,
                WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP
            ) && msg.hwnd == h
            {
                let p = crate::pt(msg.lParam);
                let (sx, sy) = (x + p.x, y + stack[0].menu.offsets().0 + p.y);
                let level = stack
                    .iter()
                    .rposition(|panel| {
                        (0..panel.menu.width).contains(&(sx - panel.x))
                            && (0..panel.menu.height - panel.menu.hidden.get())
                                .contains(&(sy - panel.y - panel.menu.offsets().0))
                    })
                    .unwrap_or(0);
                let panel = &stack[level];
                msg.hwnd = panel.h;
                msg.lParam = LPARAM(
                    (((sy - panel.y - panel.menu.offsets().0) << 16) | ((sx - panel.x) & 0xffff))
                        as isize,
                );
                let hit = panel.menu.hit(msg.lParam);
                for other in stack.iter().filter(|q| q.h != msg.hwnd) {
                    other.menu.pressed.set(None);
                }
                if msg.message == WM_MOUSEMOVE
                    && panel.menu.hit_item(msg.lParam).is_none()
                    && level + 1 < stack.len()
                {
                    continue;
                }
                if hit != panel.menu.hot.get()
                    || msg.message == WM_LBUTTONDOWN
                    || msg.message == WM_RBUTTONDOWN
                {
                    KillTimer(Some(h), 1);
                    pending = hit
                        .filter(|&i| {
                            msg.message == WM_MOUSEMOVE
                                && !panel.menu.items[i].row.children.is_empty()
                        })
                        .map(|i| (level, i));
                    stack.truncate(level + 1);
                    if pending.is_some() {
                        SetTimer(Some(h), 1, delay, None);
                    }
                }
            }
            if msg.message == WM_SYSKEYDOWN {
                stack[0].menu.done.set(true);
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if let Some(level) = stack.iter().position(|panel| panel.menu.done.get()) {
            let panel = &stack[level];
            let menu = &panel.menu;
            let Some(index) = menu.chosen.get() else {
                break;
            };
            if !menu.enabled(index) {
                menu.done.set(false);
                menu.chosen.set(None);
                continue;
            }
            if menu.items[index].row.children.is_empty() {
                choice = panel.choice();
                break;
            }
            KillTimer(Some(h), 1);
            pending = None;
            menu.done.set(false);
            menu.chosen.set(None);
            if let Some(child) = panel.submenu(index, work, msg.message == WM_KEYDOWN) {
                stack.truncate(level + 1);
                stack.push(child);
            }
        }
    }
    if GetCapture() == h {
        let _ = ReleaseCapture();
    }
    while stack.pop().is_some() {}
    choice
}

#[cfg(test)]
pub(crate) mod tests;
