use super::*;
use labels::{CommandIcon, Label};

#[derive(Default)]
pub struct Buffer {
    dc: HDC,
    bitmap: HBITMAP,
    original: HGDIOBJ,
    size: (i32, i32),
}

impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            if !self.dc.is_invalid() {
                SelectObject(self.dc, self.original);
                DeleteObject(self.bitmap.into());
                DeleteDC(self.dc);
            }
        }
    }
}

impl Buffer {
    unsafe fn prepare(&mut self, target: HDC, width: i32, height: i32) -> Option<HDC> {
        if self.size == (width, height) && !self.dc.is_invalid() {
            return Some(self.dc);
        }
        let dc = CreateCompatibleDC(Some(target));
        if dc.is_invalid() {
            return None;
        }
        let bitmap = CreateCompatibleBitmap(target, width, height);
        if bitmap.is_invalid() {
            DeleteDC(dc);
            return None;
        }
        let original = SelectObject(dc, bitmap.into());
        *self = Self {
            dc,
            bitmap,
            original,
            size: (width, height),
        };
        Some(dc)
    }
}

fn mix(start: u32, end: u32, t: f32) -> u32 {
    if t <= 0. {
        return start;
    }
    if t >= 1. {
        return end;
    }
    [0, 8, 16]
        .into_iter()
        .map(|shift| {
            let a = ((start >> shift) & 255u32) as f32;
            let b = ((end >> shift) & 255u32) as f32;
            ((a + (b - a) * t).round() as u32) << shift
        })
        .sum()
}

pub unsafe extern "system" fn edit_proc(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let result = DefSubclassProc(h, msg, w, l);
    if matches!(msg, WM_PAINT | WM_PRINTCLIENT) && GetWindowTextLengthW(h) == 0 {
        with(|a| {
            if a.editing != 2 || a.tabs.is_empty() {
                return;
            }
            let mut client = RECT::default();
            GetClientRect(h, &mut client);
            let mut rect = client;
            rect.left = a.px(4);
            rect.bottom = a.px(18);
            let label = Label::new(
                rect,
                &format!("Поиск в: {}", a.tab().title),
                if a.dark { 0xcdcdcd } else { 0x595959 },
                a.px(14),
                false,
            )
            .clipped();
            let dc = if w.0 != 0 {
                HDC(w.0 as _)
            } else {
                GetDC(Some(h))
            };
            if !dc.is_invalid() {
                labels::draw(&mut a.labels, dc, client, &[label], &[]);
                if w.0 == 0 {
                    ReleaseDC(Some(h), dc);
                }
            }
        });
    }
    result
}
pub unsafe fn font(size: i32, glyph: bool, bold: bool) -> HFONT {
    make_font(size, glyph, bold, CLEARTYPE_QUALITY)
}
unsafe fn make_font(size: i32, glyph: bool, bold: bool, quality: FONT_QUALITY) -> HFONT {
    CreateFontW(
        -size,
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
        quality,
        0,
        if glyph {
            w!("Segoe Fluent Icons")
        } else if bold {
            w!("Segoe UI Semibold")
        } else {
            w!("Segoe UI")
        },
    )
}
pub(super) unsafe fn fill(dc: HDC, r: RECT, c: u32, radius: i32) {
    let b = CreateSolidBrush(COLORREF(c));
    if radius > 0 {
        let old = SelectObject(dc, b.into());
        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
        RoundRect(dc, r.left, r.top, r.right + 1, r.bottom + 1, radius, radius);
        SelectObject(dc, pen);
        SelectObject(dc, old);
    } else {
        FillRect(dc, &r, b);
    }
    DeleteObject(b.into());
}
pub(super) unsafe fn text(
    dc: HDC,
    mut r: RECT,
    s: &str,
    c: u32,
    size: i32,
    glyph: bool,
    bold: bool,
) {
    if s.is_empty() {
        return;
    }
    if !RectVisible(dc, &r).as_bool() {
        return;
    }
    let f = make_font(size, glyph, bold, ANTIALIASED_QUALITY);
    let old = SelectObject(dc, f.into());
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, COLORREF(c));
    DrawTextW(
        dc,
        &mut s.encode_utf16().collect::<Vec<_>>(),
        &mut r,
        DT_NOPREFIX | DT_VCENTER | DT_SINGLELINE | if glyph { DT_CENTER } else { DT_END_ELLIPSIS },
    );
    SelectObject(dc, old);
    DeleteObject(f.into());
}
impl App {
    fn button_tip(&self, id: &str) -> Option<String> {
        let text = match id {
            "newtab" => "Добавить новую вкладку (CTRL+T)",
            "min" => "Свернуть",
            "max" if self.maximized => "Восстановить",
            "max" => "Развернуть",
            "exit" => "Закрыть",
            "back" => "Назад (ALT + СТРЕЛКА ВЛЕВО)",
            "forward" => "Вперёд (ALT + СТРЕЛКА ВПРАВО)",
            "up" => {
                return Some(
                    self.tab()
                        .crumbs
                        .iter()
                        .rev()
                        .nth(1)
                        .map(|(name, _)| format!("Вверх до \"{name}\" (ALT + СТРЕЛКА ВВЕРХ)"))
                        .unwrap_or_else(|| "На один уровень вверх (ALT + СТРЕЛКА ВВЕРХ)".into()),
                );
            }
            "refresh" => return Some(format!("Обновить \"{}\" (F5)", self.tab().title)),
            "new" => "Создание элемента в текущей папке.",
            "cut" => "Вырезать (CTRL+X)",
            "copy" => "Копировать (CTRL+C)",
            "paste" => "Вставить (CTRL+V)",
            "rename" => "Переименовать (F2)",
            "share" => "Поделиться",
            "delete" => "Удалить (DELETE)",
            "sort" => "Возможности сортировки и группировки.",
            "view" => "Параметры макета и просмотра.",
            "filter" => "Фильтрация элементов по типу файла.",
            "more" => "Подробнее",
            "panel" => "Отображение или скрытие области сведений (ALT+SHIFT+P)",
            "clear" => "Очистить поиск",
            _ if id.starts_with('!') => "Закрыть вкладку (CTRL+W)",
            _ => return None,
        };
        Some(text.into())
    }

    unsafe fn button(&mut self, dc: HDC, r: RECT, id: &str, glyph: &str, size: i32, enabled: bool) {
        if let Some(text) = self.button_tip(id) {
            // Disabled commands still explain their purpose, as in Explorer.
            self.tips.push((r, text));
        }
        let expanded = !id.is_empty() && self.open_crumb == id;
        let mut col = if self.dark { 0xf2f2f2 } else { 0x191919 };
        if !enabled {
            col = if self.dark { 0x777777 } else { 0x999999 };
        } else {
            self.hits.push((r, id.into()));
            if matches!(id, "min" | "max" | "exit") && self.activation.to == 0. {
                col = if self.dark { 0x797979 } else { 0x999999 };
            }
            if r.top == self.header_y(95) {
                let hover = inside(r, self.mouse);
                let alpha = self
                    .fades
                    .get(id)
                    .map_or(if hover { 1. } else { 0. }, Fade::value);
                if alpha > 0. {
                    let (base, highlight) = match (self.dark, hover && self.pressed == id) {
                        (true, true) => (25., 43.),
                        (true, false) => (25., 51.),
                        (false, true) => (255., 226.),
                        (false, false) => (255., 240.),
                    };
                    let shade = (base + (highlight - base) * alpha).round() as u32;
                    fill(dc, r, shade * 0x10101, self.px(8));
                }
            } else if expanded {
                let inset = self.px(4);
                let highlight = RECT {
                    top: r.top + inset,
                    bottom: r.bottom - inset,
                    ..r
                };
                fill(
                    dc,
                    highlight,
                    if self.dark {
                        mix(0x424242, 0x3b332e, self.activation.value())
                    } else {
                        0xebebeb
                    },
                    self.px(8),
                );
            } else if inside(r, self.mouse) {
                let v = (fraction(id) * 16.) as u32;
                let bg = if id == "exit" {
                    col = 0xffffff;
                    0x2311c4
                } else if self.dark {
                    (if self.pressed == id { 49 } else { 46 + v }) * 0x10101
                } else {
                    (240 - v) * 0x10101
                };
                fill(
                    dc,
                    r,
                    bg,
                    if matches!(id, "min" | "max" | "exit") {
                        0
                    } else {
                        self.px(8)
                    },
                );
            }
        }
        let glyph = if expanded && id.starts_with("folders:") {
            "\u{e70d}"
        } else {
            glyph
        };
        let mut ink_rect = r;
        if matches!(id, "address" | "pc") {
            ink_rect.top += self.px(1);
            ink_rect.bottom += self.px(1);
        }
        if id == "min" {
            ink_rect.left += self.px(1);
            ink_rect.right += self.px(1);
            ink_rect.top += self.px(1);
            ink_rect.bottom += self.px(1);
        }
        text(dc, ink_rect, glyph, col, self.px(size), true, false);
    }
    pub unsafe fn paint(&mut self, dest: HDC, dirty: RECT) {
        if self.tabs.is_empty() {
            return;
        }
        let w = self.width;
        let h = self.height;
        let Some(dc) = self.buffer.prepare(dest, self.px(w) + 1, self.px(h) + 1) else {
            return;
        };
        let saved = SaveDC(dc);
        if saved == 0 {
            return;
        }
        IntersectClipRect(dc, dirty.left, dirty.top, dirty.right, dirty.bottom);
        let body = self.body();
        if (self.on_gallery() || self.on_files())
            && dirty.left >= body.left
            && dirty.top >= body.top
            && dirty.right <= body.right
            && dirty.bottom <= body.bottom
        {
            if self.on_files() {
                self.paint_files(dc);
            } else {
                self.paint_gallery(dc);
            }
            BitBlt(
                dest,
                dirty.left,
                dirty.top,
                dirty.right - dirty.left,
                dirty.bottom - dirty.top,
                Some(dc),
                dirty.left,
                dirty.top,
                SRCCOPY,
            );
            RestoreDC(dc, saved);
            return;
        }
        self.tips.clear();
        let focus = self.activation.value();
        let (base, bar, field, bg, fg, line, faint) = if self.dark {
            (
                mix(0x202020, 0x1c0c00, focus),
                mix(0x2c2c2c, 0x2a211a, focus),
                mix(0x383838, 0x352d27, focus),
                0x191919,
                0xffffff,
                0x3a3a3a,
                0xd2d2d2,
            )
        } else {
            (
                0xeeeaea, 0xf8f8f8, 0xffffff, 0xffffff, 0x191919, 0xe1e1e1, 0x545454,
            )
        };
        let tab_edge = mix(0x1d1d1d, 0x190b00, focus);
        let home_body = self.body();
        let home_dirty = dirty.left < home_body.right
            && dirty.right > home_body.left
            && dirty.top < home_body.bottom
            && dirty.bottom > home_body.top;
        if self.on_home() && !home_dirty {
            self.hits.retain(|(_, id)| id.starts_with("home:"));
        } else if self.on_files() && !home_dirty {
            self.hits.retain(|(_, id)| id.starts_with("file:"));
        } else {
            self.hits.clear();
        }
        let mut labels = Vec::with_capacity(12);
        fill(dc, self.rect(0, 0, w, h), bg, 0);
        fill(dc, self.rect(0, 0, w, 40 - self.header_offset()), base, 0);
        if self.dark {
            fill(dc, self.header_rect(0, 39, w, 1), tab_edge, 0);
        }
        fill(dc, self.header_rect(0, 40, w, 48), bar, 0);
        for y in [88, 135] {
            fill(dc, self.header_rect(0, y, w, 1), line, 0);
        }
        let count = self.tabs.len() as i32;
        let tw = ((w - 192) / count).clamp(66, 240);
        let start = (self.index as i32 + 1 - (w - 192) / tw).max(0);
        let mut x = 8;
        let keyboard = GetFocus() == self.h && self.editing == 0;
        for i in start as usize..self.tabs.len() {
            if x + tw > w - 175 {
                break;
            }
            let active = i == self.index;
            let width = tw;
            let r = self.header_rect(x, 8, width, 32);
            self.hits.push((r, format!("#{i}")));
            if active || inside(r, self.mouse) {
                fill(
                    dc,
                    self.header_rect(x, 8, width, if active { 40 } else { 32 }),
                    bar,
                    self.px(15),
                );
                if active && self.dark && width > 16 {
                    fill(
                        dc,
                        self.header_rect(x + 7, 8, width - 15, 1),
                        mix(0x272727, 0x251d17, focus),
                        0,
                    );
                    for edge in [x - 1, x + width] {
                        fill(dc, self.header_rect(edge, 15, 1, 23), tab_edge, 0);
                    }
                }
            }
            if active && keyboard && self.focus_area == FocusArea::Tabs && width > 16 {
                let clip = SaveDC(dc);
                IntersectClipRect(dc, 0, 0, self.px(w), self.header_y(39));
                fill(
                    dc,
                    self.header_rect(x - 1, 8, width + 2, 42),
                    fg,
                    self.px(16),
                );
                fill(
                    dc,
                    self.header_rect(x + 1, 10, width - 2, 38),
                    bar,
                    self.px(12),
                );
                RestoreDC(dc, clip);
                fill(dc, self.header_rect(x - 1, 37, width + 2, 2), fg, 0);
            }
            if width > 42 {
                let name = &self.tabs[i].title;
                DrawIconEx(
                    dc,
                    self.px(x + 8),
                    self.header_y(16),
                    if self.tabs[i].image.0.is_invalid() {
                        self.icon
                    } else {
                        self.tabs[i].image.0
                    },
                    self.px(16),
                    self.px(16),
                    0,
                    None,
                    DI_NORMAL,
                );
                if width > 70 {
                    labels.push(Label::new(
                        self.header_rect(x + 34, 8, width - 70, 32),
                        name,
                        fg,
                        self.px(12),
                        active,
                    ));
                }
                self.button(
                    dc,
                    self.header_rect(x + width - 36, 12, 32, 24),
                    &format!("!{i}"),
                    "\u{e8bb}",
                    9,
                    true,
                );
            }
            x += width;
        }
        self.button(
            dc,
            self.header_rect(x + 7, 13, 32, 24),
            "newtab",
            "\u{e710}",
            12,
            true,
        );
        for (i, id, g) in [
            (3, "min", "\u{e921}"),
            (
                2,
                "max",
                if self.maximized {
                    "\u{e923}"
                } else {
                    "\u{e922}"
                },
            ),
            (1, "exit", "\u{e8bb}"),
        ] {
            self.button(dc, self.rect(w - 46 * i, 0, 46, 31), id, g, 10, true);
        }
        for (i, id, g, enabled) in [
            (0, "back", "\u{e72b}", !self.tab().back.is_empty()),
            (1, "forward", "\u{e72a}", !self.tab().forward.is_empty()),
            (
                2,
                "up",
                "\u{e74a}",
                self.tab().pending.is_none() && self.tab().parent.is_some(),
            ),
            (3, "refresh", "\u{e72c}", true),
        ] {
            self.button(
                dc,
                self.header_rect(11 + i * 48, 48, 32, 32),
                id,
                g,
                12,
                enabled,
            );
        }
        let sw = self.search_width();
        let end = w - sw - 19;
        for (x, width, id) in [(201, end - 201, "address"), (end + 8, sw, "search")] {
            let r = self.header_rect(x, 48, width, 32);
            let focused = matches!((self.editing, id), (1, "address") | (2, "search"));
            // The pointer state switches immediately, even during a title fade.
            let surface = if focused {
                line
            } else if id == "search" && inside(r, self.mouse) {
                if self.dark {
                    mix(0x3e3e3e, 0x3b332e, focus)
                } else {
                    0xfafafa
                }
            } else {
                field
            };
            fill(dc, r, surface, self.px(9));
            self.hits.push((r, id.into()));
            if focused {
                fill(
                    dc,
                    self.header_rect(x + 1, 49, width - 2, 30),
                    if self.dark { 0x222222 } else { 0xffffff },
                    self.px(8),
                );
                fill(
                    dc,
                    self.header_rect(x + 2, 78, width - 4, 2),
                    self.accent,
                    0,
                );
                if id == "search" {
                    text(
                        dc,
                        self.header_rect(w - 44, 48, 28, 32),
                        "\u{e721}",
                        fg,
                        self.px(12),
                        true,
                        false,
                    );
                }
            }
        }
        if self.editing != 1 {
            self.button(
                dc,
                self.header_rect(206, 49, 32, 30),
                if self.on_home() { "address" } else { "pc" },
                if self.on_home() {
                    "\u{e80f}"
                } else {
                    "\u{e7f4}"
                },
                16,
                true,
            );
            let crumbs = self.tab().crumbs.clone();
            let scale = self.scale;
            let size_px = self.px(14);
            let mut measure = |s: &str| {
                let width = self
                    .labels
                    .as_mut()
                    .and_then(|renderer| renderer.width(s, size_px).ok())
                    .map(|value| (value / scale).ceil() as i32)
                    .unwrap_or_else(|| {
                        let f = font(size_px, false, false);
                        let old = SelectObject(dc, f.into());
                        let mut size = SIZE::default();
                        GetTextExtentPoint32W(dc, &s.encode_utf16().collect::<Vec<_>>(), &mut size);
                        SelectObject(dc, old);
                        DeleteObject(f.into());
                        (size.cx as f32 / scale).ceil() as i32
                    });
                width + 17
            };
            let widths: Vec<_> = crumbs.iter().map(|(name, _)| measure(name)).collect();
            let mut x = 240;
            let mut first = 0;
            let mut needed = widths.iter().map(|width| width + 24).sum::<i32>();
            // Leave room for the final chevron and a clickable area for path editing.
            while first + 1 < crumbs.len() && needed + if first == 0 { 52 } else { 84 } > end - x {
                needed -= widths[first] + 24;
                first += 1;
            }
            let collapsed = first > 0;
            if collapsed {
                self.button(
                    dc,
                    self.header_rect(x, 49, 24, 30),
                    "folders:0",
                    "\u{e76c}",
                    10,
                    true,
                );
                self.button(
                    dc,
                    self.header_rect(x + 25, 49, 30, 30),
                    &format!("ancestors:{first}"),
                    "\u{e712}",
                    12,
                    true,
                );
                x += 57;
            }
            let count = crumbs.len();
            for (i, ((name, path), width)) in crumbs.into_iter().zip(widths).skip(first).enumerate()
            {
                let arrow = if collapsed && i == 0 {
                    0
                } else if i == 0 {
                    26
                } else {
                    24
                };
                let width = width.min(end - x - arrow - 2);
                if width < 8 {
                    break;
                }
                let id = format!("@{path}");
                if arrow > 0 {
                    self.button(
                        dc,
                        self.header_rect(x, 49, arrow, 30),
                        &format!("folders:{}", first + i),
                        "\u{e76c}",
                        10,
                        true,
                    );
                }
                x += arrow;
                let r = self.header_rect(x, 49, width, 30);
                if inside(r, self.mouse) {
                    fill(
                        dc,
                        r,
                        if self.dark { 0x484848 } else { 0xeeeeee },
                        self.px(8),
                    );
                }
                self.hits.push((r, id));
                labels.push(Label::new(
                    self.header_rect(x + 8, 47, width - 10, 32),
                    &name,
                    fg,
                    self.px(14),
                    false,
                ));
                x += width;
            }
            if count > 0 && x + 20 < end {
                self.button(
                    dc,
                    self.header_rect(x + 1, 49, 22, 30),
                    &format!("folders:{count}"),
                    "\u{e76c}",
                    10,
                    true,
                );
            }
        }
        if self.editing != 2 {
            let query = &self.tab().query;
            let label = if query.is_empty() {
                format!("Поиск в: {}", self.tab().title)
            } else {
                query.clone()
            };
            labels.push(
                Label::new(
                    self.header_rect(end + 23, 47, sw - 60, 32),
                    &label,
                    faint,
                    self.px(14),
                    false,
                )
                .clipped(),
            );
            if query.is_empty() {
                text(
                    dc,
                    self.header_rect(w - 44, 48, 28, 32),
                    "\u{e721}",
                    fg,
                    self.px(12),
                    true,
                    false,
                );
            } else {
                self.button(
                    dc,
                    self.header_rect(w - 41, 48, 28, 32),
                    "clear",
                    "\u{e8bb}",
                    12,
                    true,
                );
            }
        }
        let selected = self.counts.1 > 0;
        let mut icons = Vec::with_capacity(11);
        let compact = w < 864;
        let home = self.on_home();
        // Native Home toolbar measurements at 96 DPI, in filter-menu order.
        let (filter_width, filter_label) = [
            (102, "Фильтр"),
            (91, "Word"),
            (88, "Excel"),
            (121, "PowerPoint"),
            (138, "Изображения"),
            (95, "Видео"),
            (82, "PDF"),
        ]
        .get(self.tab().home.filter_index())
        .copied()
        .unwrap_or((102, "Фильтр"));
        let filter_more = 696 + filter_width;
        let filter = home && w >= 918 && filter_more + 40 <= w - 107;
        for (x, width, id, g, label) in [
            (10, 98, "new", "\u{ecc8}", "Создать"),
            (418, 124, "sort", "\u{e8cb}", "Сортировать"),
            (554, 128, "view", "\u{e700}", "Просмотреть"),
            (687, filter_width, "filter", "\u{e71c}", filter_label),
            (w - 107, 101, "panel", "\u{e8a1}", "Сведения"),
        ] {
            if (compact && id == "view") || (id == "filter" && !filter) {
                continue;
            }
            let short = w < 730 && id == "panel";
            let x = if short {
                match id {
                    "sort" => 420,
                    "view" => 468,
                    _ => w - 54,
                }
            } else {
                x
            };
            let width = if short { 42 } else { width };
            let enabled = (id != "new" || self.tab().can_create())
                && !((home || self.on_gallery()) && id == "sort")
                && !(self.on_gallery() && id == "view");
            let ink = if enabled {
                fg
            } else if self.dark {
                0x777777
            } else {
                0x999999
            };
            self.button(dc, self.header_rect(x, 95, width, 36), id, "", 16, enabled);
            icons.push(CommandIcon::new(
                self,
                id,
                g,
                x + if short { 21 } else { 15 },
                enabled,
            ));
            if !short {
                labels.push(Label::new(
                    self.header_rect(
                        x + if matches!(id, "sort" | "view") {
                            31
                        } else {
                            32
                        },
                        95,
                        width - 36,
                        36,
                    ),
                    label,
                    ink,
                    self.px(12),
                    false,
                ));
            }
            if id != "panel" {
                let arrow_x = x + width - if id == "filter" { 28 } else { 20 };
                text(
                    dc,
                    self.header_rect(arrow_x, 95, 14, 36),
                    "\u{e70d}",
                    ink,
                    self.px(8),
                    true,
                    false,
                );
            }
        }
        for (i, id, g) in [
            (0, "cut", "\u{e8c6}"),
            (1, "copy", "\u{e8c8}"),
            (2, "paste", "\u{e77f}"),
            (3, "rename", "\u{e8ac}"),
            (4, "share", "\u{e72d}"),
            (5, "delete", "\u{e74d}"),
        ] {
            let enabled = if id == "paste" {
                (self.on_files() || !self.tab().custom_view())
                    && windows::Win32::System::DataExchange::IsClipboardFormatAvailable(
                        CF_HDROP.0 as u32,
                    )
                    .is_ok()
            } else if id == "share" {
                self.can_share
            } else {
                selected
            };
            self.button(
                dc,
                self.header_rect(122 + 48 * i, 95, 40, 36),
                id,
                "",
                16,
                enabled,
            );
            icons.push(CommandIcon::new(self, id, g, 142 + 48 * i, enabled));
        }
        let more = if compact {
            549
        } else if filter {
            filter_more
        } else {
            692
        };
        self.button(dc, self.header_rect(more, 95, 40, 36), "more", "", 16, true);
        icons.push(CommandIcon::new(self, "more", "\u{e712}", more + 20, true));
        for x in [115, 408, if compact { -2 } else { more - 5 }] {
            fill(
                dc,
                self.header_rect(x, 97, 1, 32),
                if self.dark { 0x272727 } else { line },
                0,
            );
        }
        let header = self.rect(0, 0, w, 136 - self.header_offset());
        if RectVisible(dc, &header).as_bool() {
            labels::draw(&mut self.labels, dc, header, &labels, &icons);
        }
        if self.side_visible {
            let side = self.side_rect();
            if RectVisible(dc, &side).as_bool() {
                let saved = SaveDC(dc);
                IntersectClipRect(dc, side.left, side.top, side.right, side.bottom);
                self.side.paint(
                    dc,
                    side,
                    self.scale,
                    self.dark,
                    &self.tabs[self.index].path,
                    self.mouse,
                    keyboard && self.focus_area == FocusArea::Tree,
                );
                RestoreDC(dc, saved);
            }
            fill(
                dc,
                self.content_rect(self.side_width, 3),
                if self.dark { 0x202020 } else { base },
                0,
            );
            fill(
                dc,
                self.content_rect(self.side_width + 1, 1),
                if self.dark { 0x2b2b2b } else { bar },
                0,
            );
        }
        if home && home_dirty {
            self.paint_home(dc);
        }
        if self.on_gallery() && home_dirty {
            self.paint_gallery(dc);
        }
        if self.on_files() && home_dirty {
            self.paint_files(dc);
        }
        if self.panel != 0 && RectVisible(dc, &self.content_rect(w - 290, 290)).as_bool() {
            self.preview.paint(
                dc,
                self.content_rect(w - 290, 290),
                self.scale,
                self.dark,
                self.panel == 2,
            );
        }
        fill(
            dc,
            self.rect(0, h - 24, w, 24),
            if self.dark { 0x1c1c1c } else { base },
            0,
        );
        let selection = if !selected {
            String::new()
        } else if !self.selected_size.is_empty() {
            format!("Выбран 1 элемент: {}", self.selected_size)
        } else if self.counts.1 == 1 {
            "Выбран 1 элемент".into()
        } else {
            format!("Выбрано: {}", self.counts.1)
        };
        let face = font(self.px(12), false, false);
        let previous = SelectObject(dc, face.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(if self.dark { 0xdedede } else { fg }));
        let mut bounds = self.rect(14, h - 24, w - 80, 24);
        let item_count = if home {
            self.home_item_count()
        } else if self.on_gallery() {
            self.gallery_library.entries.len()
        } else {
            self.counts.0 as usize
        };
        let search_status = self
            .tab()
            .results
            .as_ref()
            .map(|search| {
                if search.is_incomplete() {
                    "Поиск прерван; обновите результаты"
                } else if search.is_pending() && search.is_indexing() {
                    "Индексация папки и поиск…"
                } else if search.is_pending() {
                    match search.backend() {
                        find::SearchBackend::Index => "Поиск по встроенному индексу…",
                        find::SearchBackend::Everything => "Поиск по индексу…",
                        _ => "Выполняется поиск…",
                    }
                } else {
                    ""
                }
            })
            .unwrap_or_else(|| {
                self.tab().files.as_ref().map_or("", |files| {
                    if files.model.error.is_some() {
                        "Не удалось прочитать папку"
                    } else if files.model.loading {
                        "Загрузка файлов…"
                    } else {
                        ""
                    }
                })
            });
        for label in [
            format!("Элементов: {}", item_count),
            selection,
            search_status.into(),
        ] {
            if bounds.left >= bounds.right {
                break;
            }
            if label.is_empty() {
                continue;
            }
            let mut label: Vec<_> = label.encode_utf16().collect();
            let mut size = SIZE::default();
            GetTextExtentPoint32W(dc, &label, &mut size);
            DrawTextW(
                dc,
                &mut label,
                &mut bounds,
                DT_NOPREFIX | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            let x = bounds.left + size.cx + self.px(10);
            if x >= bounds.right {
                break;
            }
            fill(
                dc,
                RECT {
                    left: x,
                    right: x + self.px(1),
                    top: self.px(h - 18),
                    bottom: self.px(h - 6),
                },
                if self.dark { 0xf7f7f7 } else { 0x474747 },
                0,
            );
            bounds.left = x + self.px(11);
        }
        SelectObject(dc, previous);
        DeleteObject(face.into());
        if self.on_files() || !self.tab().custom_view() {
            let details = self.details_mode;
            fill(
                dc,
                self.rect(w - if details { 52 } else { 28 }, h - 24, 24, 24),
                if self.dark { 0x636363 } else { 0xdddddd },
                0,
            );
            fill(
                dc,
                self.rect(w - if details { 51 } else { 27 }, h - 23, 22, 22),
                if self.dark { 0x4d4d4d } else { 0xdddddd },
                0,
            );
            self.button(
                dc,
                self.rect(w - 52, h - 24, 24, 24),
                "details",
                "",
                16,
                true,
            );
            self.button(dc, self.rect(w - 28, h - 24, 24, 24), "icons", "", 16, true);
            let ink = if self.dark { 0xb7b7b9 } else { 0x515151 };
            let paper = if self.dark { 0 } else { base };
            fill(
                dc,
                self.rect(w - 47, h - 19, 16, 16),
                if self.dark { 0xc0c0c2 } else { ink },
                self.px(4),
            );
            for offset in [8, 11, 14, 17] {
                fill(dc, self.rect(w - 45, h - 24 + offset, 12, 1), paper, 0);
            }
            fill(dc, self.rect(w - 24, h - 20, 16, 16), ink, self.px(4));
            fill(dc, self.rect(w - 22, h - 18, 12, 10), paper, 0);
            fill(dc, self.rect(w - 21, h - 17, 10, 8), fg, 0);
            fill(dc, self.rect(w - 22, h - 7, 12, 1), paper, 0);
        }
        BitBlt(
            dest,
            dirty.left,
            dirty.top,
            dirty.right - dirty.left,
            dirty.bottom - dirty.top,
            Some(dc),
            dirty.left,
            dirty.top,
            SRCCOPY,
        );
        RestoreDC(dc, saved);
    }
}
