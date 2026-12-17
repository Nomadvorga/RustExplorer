use super::*;
use labels::Label;
use paint::fill;
use windows::Win32::{
    Graphics::Gdi::{
        GetSysColor, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW,
        COLOR_WINDOWTEXT,
    },
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        WindowsAndMessaging::{
            SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        },
    },
};

unsafe fn high_contrast_palette() -> Option<(u32, u32, u32, u32, u32)> {
    let mut contrast = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    SystemParametersInfoW(
        SPI_GETHIGHCONTRAST,
        contrast.cbSize,
        Some((&mut contrast as *mut HIGHCONTRASTW).cast()),
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
    )
    .ok()?;
    if !contrast.dwFlags.contains(HCF_HIGHCONTRASTON) {
        return None;
    }
    Some((
        GetSysColor(COLOR_WINDOW),
        GetSysColor(COLOR_WINDOWTEXT),
        GetSysColor(COLOR_HIGHLIGHT),
        GetSysColor(COLOR_HIGHLIGHTTEXT),
        GetSysColor(COLOR_GRAYTEXT),
    ))
}

const SECTIONS: [(i32, i32, &str, &str); 3] = [
    (58, 111, "\u{e823}", "Недавние"),
    (177, 120, "\u{e734}", "Избранное"),
    (305, 142, "\u{e716}", "Общий доступ"),
];
const EMPTY: [&[&str]; 3] = [
    &[
        "Здесь отображаются последние действия",
        "Здесь вы получите быстрый доступ к недавно использованным",
        "файлам.",
    ],
    &[
        "Здесь будет находиться избранное",
        "Выберите файл, а затем нажмите кнопку \"Добавить в избранное\",",
        "чтобы получить к нему доступ.",
    ],
    &[
        "Пока нет общих файлов",
        "Когда вашей учетной записи будет предоставлен доступ к какому-",
        "либо файлу, здесь вы сможете быстро получить доступ к этому",
        "файлу.",
    ],
];

impl App {
    pub unsafe fn paint_home(&mut self, dc: HDC) {
        let bounds = self.body();
        let scale = self.scale;
        let px = |v: i32| (v as f32 * scale).round() as i32;
        let w = ((bounds.right - bounds.left) as f32 / scale).round() as i32;
        let h = ((bounds.bottom - bounds.top) as f32 / scale).round() as i32;
        if w <= 0 || h <= 0 {
            return;
        }
        let saved = SaveDC(dc);
        IntersectClipRect(dc, bounds.left, bounds.top, bounds.right, bounds.bottom);
        let contrast = high_contrast_palette();
        let high_contrast = contrast.is_some();
        let (bg, fg, dim, hover, selected, pin) = if let Some((bg, fg, selected, _, dim)) = contrast
        {
            (bg, fg, dim, bg, selected, fg)
        } else if self.dark {
            (0x191919, 0xffffff, 0xcbcbcb, 0x262626, 0x272727, 0x909090)
        } else {
            (0xffffff, 0x191919, 0x555555, 0xf3f3f3, 0xebebeb, 0x666666)
        };
        let accent = contrast.map_or(self.accent, |palette| palette.2);
        let highlight_text = contrast.map(|palette| palette.3);
        fill(dc, bounds, bg, 0);
        // Only the three sections at the current theme/DPI can be reused.
        // Dropping old bitmaps prevents monitor/theme changes growing GDI usage.
        let art_size = px(148);
        self.library
            .art
            .retain(|&(_, dark, size), _| dark == self.dark && size == art_size);
        let page = &mut self.tabs[self.index].home;
        let keyboard = page.keyboard && self.focus_area == FocusArea::Files && self.editing == 0;
        let entries = &self.library.entries;
        let folders = entries.iter().take_while(|e| e.folder).count();
        page.columns = ((w - 8) / 284).max(1) as usize;
        let header = page.files_header(folders);
        let files: Vec<_> = entries
            .iter()
            .enumerate()
            .skip(folders)
            .filter(|(_, e)| page.matches(e))
            .collect();
        let content = header
            + if page.hide_files {
                54
            } else if files.is_empty() {
                340
            } else {
                110 + 44 * files.len() as i32
            };
        page.limit = (content - h).max(0) as f32;
        page.scroll = page.scroll.min(page.limit);
        page.visible.clear();
        let offset = (page.scroll * scale).round() as i32;
        let local = |x, y, width, height| RECT {
            left: px(x),
            top: px(y) - offset,
            right: px(x + width),
            bottom: px(y + height) - offset,
        };
        let rect = |x, y, width, height| {
            let mut r = local(x, y, width, height);
            OffsetRect(&mut r, bounds.left, bounds.top);
            r
        };
        let in_view = |r: RECT| {
            r.left < bounds.right
                && r.right > bounds.left
                && r.top < bounds.bottom
                && r.bottom > bounds.top
        };
        // Focus rings extend three logical pixels outside an item's hit box.
        let drawable = |mut r: RECT| {
            InflateRect(&mut r, px(3), px(3));
            in_view(r)
        };
        let mut labels = Vec::new();
        let ring = |mut r: RECT, diameter: i32, color, thickness: i32| {
            fill(dc, r, color, px(diameter));
            InflateRect(&mut r, -px(thickness), -px(thickness));
            fill(dc, r, bg, px(diameter - 2 * thickness));
        };
        let item = |r: RECT, path: &str, hot: bool| {
            let chosen = page.selected.iter().any(|s| s.eq_ignore_ascii_case(path));
            if keyboard && page.cursor.as_deref() == Some(path) {
                let mut outer = r;
                InflateRect(&mut outer, px(3), px(3));
                ring(outer, 14, fg, 2);
            }
            if chosen {
                fill(dc, r, accent, px(8));
                let mut inner = r;
                InflateRect(&mut inner, -px(2), -px(2));
                fill(
                    dc,
                    inner,
                    if !high_contrast && hot && self.dark {
                        0x333333
                    } else {
                        selected
                    },
                    px(4),
                );
            } else if hot {
                if high_contrast {
                    ring(r, 8, fg, 1);
                } else {
                    fill(dc, r, hover, px(8));
                }
            }
            if let Some(ink) = highlight_text.filter(|_| chosen) {
                (ink, ink, ink)
            } else {
                (fg, dim, pin)
            }
        };
        let mut symbols = Vec::new();
        let mut symbol = |r: RECT, s: &str, ink, size| {
            if r.right > 0
                && r.left < bounds.right - bounds.left
                && r.bottom > 0
                && r.top < bounds.bottom - bounds.top
            {
                symbols.push(Label::new(r, s, ink, px(size), false).symbol());
            }
        };
        let mut label = |x, y, width, height, s: &str, color, size, bold| {
            let r = local(x, y, width, height);
            if r.right > r.left
                && r.right > 0
                && r.left < bounds.right - bounds.left
                && r.bottom > 0
                && r.top < px(h)
            {
                let (ink, opacity) = if !high_contrast && color == dim && self.dark {
                    (fg, 197)
                } else {
                    (color, 255)
                };
                labels.push(Label::new(r, s, ink, px(size), bold).home(opacity));
            }
        };
        self.hits.push((bounds, "home:background".into()));
        let mut hit = |r: RECT, id: String| {
            let mut clipped = RECT::default();
            if !IntersectRect(&mut clipped, &bounds, &r).as_bool() {
                return false;
            }
            self.hits.push((clipped, id));
            inside(clipped, self.mouse)
        };
        let toggles = if page.filter == 0 {
            vec![
                (0, page.hide_folders, "home:folders"),
                (header, page.hide_files, "home:files"),
            ]
        } else {
            vec![(header, page.hide_files, "home:files")]
        };
        for (y, closed, id) in toggles {
            let r = rect(14, y + 6, 36, 36);
            if !drawable(r) {
                continue;
            }
            if keyboard && y == header && page.section_focus == Some(SectionFocus::Toggle) {
                ring(rect(11, y + 3, 42, 42), 16, fg, 2);
            }
            if hit(r, id.into()) {
                fill(dc, r, hover, px(8));
            }
            symbol(
                local(16, y + 9, 32, 32),
                if closed { "\u{e76c}" } else { "\u{e70d}" },
                fg,
                14,
            );
        }
        if page.filter == 0 {
            label(58, 14, 220, 21, "Быстрый доступ", fg, 14, true);
        }
        if page.filter == 0 && !page.hide_folders {
            for (i, e) in entries[..folders].iter().enumerate() {
                let x = (i % page.columns) as i32 * 284;
                let y = (i / page.columns) as i32 * 60;
                // This is the complete navigation/selection order, not just
                // viewport hits. Keep it even when drawing the row is skipped.
                page.visible.push((i, y + 45));
                let r = rect(x + 14, y + 48, 264, 58);
                if !drawable(r) {
                    continue;
                }
                let hot = hit(r, format!("home:item:{i}"));
                let (ink, secondary, pin_ink) = item(r, &e.path, hot);
                if let Some(image) = &e.image {
                    image.draw(dc, rect(x + 90, y + 53, 48, 48));
                }
                label(x + 150, y + 53, 115, 16, &e.name, ink, 12, false);
                label(x + 150, y + 69, 115, 16, &e.location, secondary, 12, false);
                if e.pinned {
                    symbol(local(x + 150, y + 85, 18, 16), "\u{e841}", pin_ink, 10);
                    symbol(local(x + 150, y + 85, 18, 16), "\u{e718}", pin_ink, 10);
                }
            }
        }
        for (i, (x, width, glyph, title)) in SECTIONS.into_iter().enumerate() {
            let mut r = rect(x, header + 9, width, 31);
            if !drawable(r) {
                continue;
            }
            let hot = hit(r, format!("home:section:{i}"));
            if keyboard && page.section_focus == Some(SectionFocus::Tab(i)) {
                ring(rect(x - 1, header + 9, width + 2, 31), 28, fg, 2);
                InflateRect(&mut r, -px(2), -px(3));
            }
            let active = page.section == i;
            let color = if high_contrast {
                if active || hot {
                    highlight_text.unwrap()
                } else {
                    fg
                }
            } else if active {
                if self.dark {
                    0
                } else {
                    0xffffff
                }
            } else {
                fg
            };
            fill(
                dc,
                r,
                if high_contrast {
                    if active || hot {
                        selected
                    } else {
                        bg
                    }
                } else if active {
                    accent
                } else if hot {
                    selected
                } else if self.dark {
                    0x272727
                } else {
                    hover
                },
                px(31),
            );
            symbol(local(x + 5, header + 9, 30, 31), glyph, color, 16);
            label(x + 36, header + 7, width - 39, 32, title, color, 14, false);
        }
        if !page.hide_files && !files.is_empty() {
            let date = ((w * 3 + 494) / 7).max(282);
            let action = (w * 5 / 7 + 29).max(date + 145);
            for (x, s) in [(90, "Имя"), (date, "Дата доступа"), (action, "Действие")]
            {
                label(x, header + 61, 130, 26, s, fg, 14, false);
            }
            for (row, (i, e)) in files.into_iter().enumerate() {
                let y = header + 128 + row as i32 * 44;
                page.visible.push((i, y - 23));
                let r = rect(14, y - 20, w - 28, 40);
                if !drawable(r) {
                    continue;
                }
                let hot = hit(r, format!("home:item:{i}"));
                let (ink, secondary, _) = item(r, &e.path, hot);
                if let Some(image) = &e.image {
                    image.draw(dc, rect(90, y - 16, 32, 32));
                }
                let actions = hot && date > 350;
                let width = date - 134 - if actions { 136 } else { 24 };
                label(134, y - 16, width, 16, &e.name, ink, 12, false);
                label(134, y, width, 16, &e.location, secondary, 12, false);
                label(date, y - 16, 145, 32, &e.date, secondary, 12, false);
                if actions {
                    for (dx, id, glyph) in [
                        (108, "location", "\u{e838}"),
                        (68, "link", "\u{e71b}"),
                        (28, "more", "\u{e712}"),
                    ] {
                        let r = rect(date - dx - 16, y - 16, 32, 32);
                        let action_hot = hit(r, format!("home:{id}:{i}"));
                        if action_hot {
                            fill(dc, r, selected, px(8));
                        }
                        let action_ink = if high_contrast && action_hot {
                            highlight_text.unwrap()
                        } else {
                            secondary
                        };
                        symbol(local(date - dx - 16, y - 16, 32, 32), glyph, action_ink, 16);
                    }
                }
            }
        } else if !page.hide_files && self.library.loaded {
            let section = page.section;
            let size = px(148);
            let r = rect((w + 1) / 2 - 74, header + 97, 148, 148);
            if in_view(r) {
                let art = self
                    .library
                    .art
                    .entry((section, self.dark, size))
                    .or_insert_with(|| data::illustration(section, self.dark, size));
                if let Some(image) = art {
                    image.draw(dc, r);
                }
            }
            let lines = EMPTY[section];
            for (n, line) in lines.iter().enumerate() {
                let r = local(8, header + 243 + n as i32 * 20, w - 16 + w % 2, 20);
                if r.bottom > 0 && r.top < bounds.bottom - bounds.top {
                    labels.push(Label::new(r, line, fg, px(12), n == 0).centered());
                }
            }
        }
        labels.extend(symbols);
        labels::draw(&mut self.labels, dc, bounds, &labels, &[]);
        if page.limit > 0. {
            let track = px(h - 32).max(1);
            let length = ((track as f32 * h as f32 / content as f32).round() as i32)
                .max(px(16))
                .min(track);
            page.travel = track - length;
            let top = bounds.top
                + px(16)
                + (page.scroll / page.limit * page.travel as f32).round() as i32;
            let wide = page.drag.is_some()
                || (inside(bounds, self.mouse) && self.mouse.x >= bounds.right - px(12));
            page.thumb = RECT {
                left: bounds.right - px(if wide { 10 } else { 3 }),
                right: bounds.right - px(if wide { 4 } else { 1 }),
                top,
                bottom: top + length,
            };
            if wide || inside(bounds, self.mouse) || page.motion.is_some() {
                fill(dc, page.thumb, pin, px(if wide { 6 } else { 2 }));
            }
        }
        RestoreDC(dc, saved);
    }
}
