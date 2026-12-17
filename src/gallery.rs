use super::*;
use std::{collections::HashMap, time::Instant};
mod data;
mod layout;
pub use data::{Library, READY};
use layout::{Box2, Layout};

pub const PATH: &str = "::{E88865EA-0E1C-4E20-9AA6-EDCD0212C87C}";

struct Motion {
    at: Instant,
    from: f32,
    to: f32,
}
struct Reflow {
    at: Instant,
    old: HashMap<usize, Box2>,
}
pub struct Page {
    layout: Layout,
    width: f32,
    revision: u64,
    target_height: f32,
    scroll: f32,
    limit: f32,
    motion: Option<Motion>,
    reflow: Option<Reflow>,
    drag: Option<(i32, f32)>,
    thumb: RECT,
    travel: i32,
    pub cursor: Option<usize>,
    anchor: Option<usize>,
    pub selected: Vec<usize>,
    paths: Vec<String>,
    shell_indices: HashMap<String, i32>,
    shell_count: i32,
    frame_armed: bool,
}
impl Default for Page {
    fn default() -> Self {
        Self {
            layout: Layout::default(),
            width: 0.,
            revision: u64::MAX,
            target_height: 160.,
            scroll: 0.,
            limit: 0.,
            motion: None,
            reflow: None,
            drag: None,
            thumb: RECT::default(),
            travel: 0,
            cursor: None,
            anchor: None,
            selected: vec![],
            paths: vec![],
            shell_indices: HashMap::new(),
            shell_count: -1,
            frame_armed: false,
        }
    }
}

impl Tab {
    pub fn is_gallery(&self) -> bool {
        self.path.eq_ignore_ascii_case(PATH)
    }
    pub fn custom_view(&self) -> bool {
        self.files.is_some() || self.is_home() || self.is_gallery()
    }
}

fn progress(at: Instant, seconds: f32) -> f32 {
    let t = (at.elapsed().as_secs_f32() / seconds).min(1.);
    1. - (1. - t).powi(3)
}
impl Page {
    pub fn restore_zoom(&mut self) {
        let height = crate::folder_view::load(PATH)
            .filter(|v| v.mode == -1)
            .map_or(160., |v| v.size as f32 / 10.);
        if self.target_height != height {
            self.target_height = height;
            self.width = 0.;
        }
    }
    unsafe fn schedule(&mut self, h: HWND) {
        if !self.frame_armed {
            self.frame_armed = true;
            SetTimer(Some(h), 9, 16, None);
        }
    }
    fn sample(&mut self) -> bool {
        let mut moving = false;
        if let Some(m) = &self.motion {
            let p = progress(m.at, 0.20);
            self.scroll = (m.from + (m.to - m.from) * p).clamp(0., self.limit);
            moving = p < 1.;
            if !moving {
                self.motion = None;
            }
        }
        if self
            .reflow
            .as_ref()
            .is_some_and(|m| m.at.elapsed().as_secs_f32() >= 0.18)
        {
            self.reflow = None;
        }
        moving || self.reflow.is_some()
    }
    fn jump(&mut self, y: f32) {
        self.motion = None;
        self.scroll = y.clamp(0., self.limit);
    }
    fn goal(&mut self, y: f32, animate: bool) {
        self.sample();
        let y = y.clamp(0., self.limit);
        if animate && (y - self.scroll).abs() > 0.5 {
            self.motion = Some(Motion {
                at: Instant::now(),
                from: self.scroll,
                to: y,
            });
        } else {
            self.jump(y);
        }
    }
    fn tile(&self, index: usize) -> Box2 {
        let target = self.layout.tiles[index];
        self.reflow
            .as_ref()
            .and_then(|m| {
                m.old
                    .get(&index)
                    .map(|old| old.blend(target, progress(m.at, 0.18)))
            })
            .unwrap_or(target)
    }
    fn rebuild(
        &mut self,
        entries: &[data::Entry],
        revision: u64,
        width: f32,
        height: f32,
        animate: bool,
    ) {
        self.sample();
        if self.width == width && self.revision == revision {
            self.limit = (self.layout.height - height).max(0.);
            self.scroll = self.scroll.clamp(0., self.limit);
            if let Some(motion) = &mut self.motion {
                motion.to = motion.to.clamp(0., self.limit);
            }
            return;
        }
        let same = self.revision == revision;
        let anchor = self
            .layout
            .tiles
            .iter()
            .enumerate()
            .find(|(_, r)| r.y + r.h >= self.scroll)
            .map(|(i, r)| (i, r.y - self.scroll));
        let anchor_path =
            anchor.and_then(|(i, offset)| self.paths.get(i).cloned().map(|p| (p, offset)));
        let at_top = self.scroll <= 0.5;
        let old = if animate && same {
            self.layout
                .tiles
                .iter()
                .enumerate()
                .filter(|(_, r)| {
                    r.y + r.h >= self.scroll - height * 0.25 && r.y <= self.scroll + height * 1.25
                })
                .map(|(i, _)| (i, self.tile(i)))
                .collect()
        } else {
            HashMap::new()
        };
        self.layout = layout::arrange(entries, width, self.target_height);
        self.width = width;
        self.revision = revision;
        self.limit = (self.layout.height - height).max(0.);
        if same {
            if let Some((i, offset)) = anchor {
                if let Some(r) = self.layout.tiles.get(i) {
                    self.scroll = (r.y - offset).clamp(0., self.limit);
                }
            }
        } else {
            let new: HashMap<_, _> = entries
                .iter()
                .enumerate()
                .map(|(i, e)| (e.path.as_str(), i))
                .collect();
            let remap = |i: usize| self.paths.get(i).and_then(|p| new.get(p.as_str()).copied());
            self.selected = self.selected.iter().filter_map(|i| remap(*i)).collect();
            self.cursor = self.cursor.and_then(remap);
            self.anchor = self.anchor.and_then(remap);
            if !at_top {
                if let Some((path, offset)) = anchor_path {
                    if let Some(r) = new
                        .get(path.as_str())
                        .and_then(|i| self.layout.tiles.get(*i))
                    {
                        self.scroll = (r.y - offset).clamp(0., self.limit);
                    }
                }
            }
            self.paths = entries.iter().map(|e| e.path.clone()).collect();
            self.shell_indices.clear();
            self.shell_count = -1;
        }
        self.scroll = self.scroll.clamp(0., self.limit);
        self.motion = None;
        self.reflow = (!old.is_empty()).then(|| Reflow {
            at: Instant::now(),
            old,
        });
    }
    pub fn drag(&mut self, p: POINT) -> bool {
        let Some((y, start)) = self.drag else {
            return false;
        };
        self.jump(start + (p.y - y) as f32 * self.limit / self.travel.max(1) as f32);
        true
    }
    pub fn release(&mut self) {
        self.drag = None;
    }
}

impl App {
    pub fn on_gallery(&self) -> bool {
        self.tabs.get(self.index).is_some_and(Tab::is_gallery)
    }
    pub unsafe fn gallery_frame(&mut self) {
        if !self.on_gallery() {
            KillTimer(Some(self.h), 9);
            for tab in &mut self.tabs {
                tab.gallery.frame_armed = false;
            }
            return;
        }
        if !self.tabs[self.index].gallery.sample() && !self.gallery_library.appearing() {
            KillTimer(Some(self.h), 9);
            self.tabs[self.index].gallery.frame_armed = false;
        }
        InvalidateRect(Some(self.h), Some(&self.body()), false);
    }
    pub unsafe fn gallery_redraw_frame(&mut self) {
        if animations_enabled() {
            self.tabs[self.index].gallery.schedule(self.h);
        } else {
            InvalidateRect(Some(self.h), Some(&self.body()), false);
        }
    }
    pub unsafe fn gallery_wheel(&mut self, delta: i32, zoom: bool) {
        let animate = animations_enabled();
        let page = &mut self.tabs[self.index].gallery;
        if zoom {
            page.target_height =
                (page.target_height * (if delta > 0 { 1.12 } else { 1. / 1.12 })).clamp(80., 300.);
            crate::folder_view::save(
                PATH,
                crate::folder_view::Setting {
                    mode: -1,
                    size: (page.target_height * 10.).round() as i32,
                },
            );
            page.width = 0.;
        } else {
            let goal =
                page.motion.as_ref().map_or(page.scroll, |m| m.to) - delta as f32 / 120. * 130.;
            page.goal(goal, animate);
        }
        if animate {
            page.schedule(self.h);
        } else {
            InvalidateRect(Some(self.h), Some(&self.body()), false);
        }
    }
    pub unsafe fn gallery_press(&mut self, p: POINT) -> bool {
        if !self.on_gallery() || !inside(self.body(), p) {
            return false;
        }
        let body = self.body();
        let scale = self.scale;
        let page = &mut self.tabs[self.index].gallery;
        if p.x >= body.right - (12. * scale) as i32 {
            if inside(page.thumb, p) {
                page.drag = Some((p.y, page.scroll));
                SetCapture(self.h);
            } else {
                page.jump(
                    (p.y - body.top) as f32 / (body.bottom - body.top).max(1) as f32 * page.limit,
                );
            }
            InvalidateRect(Some(self.h), Some(&body), false);
            return true;
        }
        false
    }
    pub unsafe fn gallery_select(&mut self, index: Option<usize>, ctrl: bool, shift: bool) {
        let tab = &mut self.tabs[self.index];
        let page = &mut tab.gallery;
        if let Some(index) = index.filter(|i| *i < self.gallery_library.entries.len()) {
            if shift {
                let anchor = page.anchor.unwrap_or(index);
                if !ctrl {
                    page.selected.clear();
                }
                for i in anchor.min(index)..=anchor.max(index) {
                    if !page.selected.contains(&i) {
                        page.selected.push(i);
                    }
                }
            } else if ctrl {
                if let Some(at) = page.selected.iter().position(|i| *i == index) {
                    page.selected.remove(at);
                } else {
                    page.selected.push(index);
                }
                page.anchor = Some(index);
            } else {
                page.selected = vec![index];
                page.anchor = Some(index);
            }
            page.cursor = Some(index);
        } else if !ctrl {
            page.selected.clear();
            page.cursor = None;
            page.anchor = None;
        }
        // Keep the hidden real Shell selection in sync for native file commands.
        if let Ok(view) = tab.view.inner.GetCurrentView::<IFolderView2>() {
            let _ = view.SelectItem(-1, SVSI_DESELECTOTHERS.0 as u32);
            let targets: std::collections::HashSet<_> = page
                .selected
                .iter()
                .filter_map(|i| {
                    self.gallery_library
                        .entries
                        .get(*i)
                        .map(|e| e.path.to_lowercase())
                })
                .collect();
            let count = view.ItemCount(SVGIO_ALLVIEW).unwrap_or(0);
            if page.shell_count != count
                || targets.iter().any(|p| {
                    page.shell_indices.get(p).is_some_and(|i| {
                        view.GetItem::<IShellItem>(*i)
                            .ok()
                            .and_then(|i| location::name(&i, SIGDN_FILESYSPATH))
                            .is_none_or(|actual| !actual.eq_ignore_ascii_case(p))
                    })
                })
            {
                page.shell_indices.clear();
                page.shell_count = count;
            }
            if targets.iter().any(|p| !page.shell_indices.contains_key(p)) {
                for i in 0..count {
                    if let Some(path) = view
                        .GetItem::<IShellItem>(i)
                        .ok()
                        .and_then(|i| location::name(&i, SIGDN_FILESYSPATH))
                    {
                        page.shell_indices.insert(path.to_lowercase(), i);
                        if targets.iter().all(|p| page.shell_indices.contains_key(p)) {
                            break;
                        }
                    }
                }
            }
            for path in targets {
                if let Some(i) = page.shell_indices.get(&path) {
                    let _ = view.SelectItem(*i, SVSI_SELECT.0 as u32);
                }
            }
        }
        self.tick();
        self.redraw();
    }
    pub unsafe fn gallery_sync_selection(&mut self) {
        if !self.on_gallery() {
            return;
        }
        let Ok(items) = self
            .tab()
            .view
            .inner
            .GetCurrentView::<IFolderView2>()
            .and_then(|v| v.GetSelection(false))
        else {
            return;
        };
        let paths: std::collections::HashSet<_> = (0..items.GetCount().unwrap_or(0))
            .filter_map(|i| {
                items
                    .GetItemAt(i)
                    .ok()
                    .and_then(|i| location::name(&i, SIGDN_FILESYSPATH))
            })
            .map(|p| p.to_lowercase())
            .collect();
        let selected: Vec<_> = self
            .gallery_library
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| paths.contains(&e.path.to_lowercase()))
            .map(|(i, _)| i)
            .collect();
        let page = &mut self.tabs[self.index].gallery;
        page.selected = selected;
        if page.cursor.is_none_or(|i| !page.selected.contains(&i)) {
            page.cursor = page.selected.first().copied();
        }
    }
    pub unsafe fn gallery_action(&mut self, id: &str) {
        if let Some(i) = id
            .strip_prefix("gallery:item:")
            .and_then(|s| s.parse().ok())
        {
            self.gallery_select(Some(i), down(VK_CONTROL), down(VK_SHIFT));
        } else if let Some(i) = id
            .strip_prefix("gallery:year:")
            .and_then(|s| s.parse::<usize>().ok())
        {
            let page = &mut self.tabs[self.index].gallery;
            if let Some(group) = page.layout.groups.get(i) {
                page.goal(group.y, animations_enabled());
                page.schedule(self.h);
            }
        } else if id == "gallery:background" {
            self.gallery_select(None, false, false);
        }
        InvalidateRect(Some(self.h), Some(&self.body()), false);
    }
    pub unsafe fn gallery_open(&self, id: &str) {
        if let Some(entry) = id
            .strip_prefix("gallery:item:")
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|i| self.gallery_library.entries.get(i))
        {
            ShellExecuteW(
                Some(self.h),
                None,
                &HSTRING::from(&entry.path),
                None,
                None,
                SW_SHOWNORMAL,
            );
        }
    }
    pub unsafe fn gallery_rename_target(&mut self, path: &str) -> Option<(RECT, String)> {
        let index = self
            .gallery_library
            .entries
            .iter()
            .position(|e| e.path.eq_ignore_ascii_case(path))?;
        let body = self.body();
        let height = (body.bottom - body.top) as f32 / self.scale;
        let page = &mut self.tabs[self.index].gallery;
        let tile = *page.layout.tiles.get(index)?;
        page.jump(page.scroll.min(tile.y).max(tile.y + tile.h - height));
        let top = body.top + ((tile.y + tile.h - page.scroll) * self.scale) as i32
            - (26. * self.scale) as i32;
        let left = body.left + (tile.x * self.scale) as i32;
        let rect = RECT {
            left,
            top: top.max(body.top),
            right: (left + (tile.w * self.scale) as i32)
                .min(body.right - (48. * self.scale) as i32),
            bottom: (top + (26. * self.scale) as i32).min(body.bottom),
        };
        InvalidateRect(Some(self.h), Some(&body), false);
        Some((rect, self.gallery_library.entries[index].name.clone()))
    }
    pub unsafe fn gallery_key(&mut self, k: VIRTUAL_KEY, ctrl: bool, shift: bool) -> bool {
        if ctrl && k == VK_A {
            self.tabs[self.index].gallery.selected =
                (0..self.gallery_library.entries.len()).collect();
            // Shell SelectAll is handled by the existing real view command.
            let _ = commands::run(
                self.h,
                &self.tab().view.inner,
                "selectall",
                POINT::default(),
            );
            self.tick();
            self.redraw();
            return true;
        }
        let height = (self.body().bottom - self.body().top) as f32 / self.scale;
        let page = &mut self.tabs[self.index].gallery;
        let current = page.cursor.unwrap_or(0);
        let n = page.layout.tiles.len();
        if n == 0 {
            return matches!(k, VK_HOME | VK_END | VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT);
        }
        let index = match k {
            VK_HOME => 0,
            VK_END => n - 1,
            VK_LEFT => current.saturating_sub(1),
            VK_RIGHT => (current + 1).min(n - 1),
            VK_UP | VK_DOWN => {
                let here = page.layout.tiles[current.min(n - 1)];
                page.layout
                    .tiles
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| {
                        if k == VK_DOWN {
                            r.y > here.y + 1.
                        } else {
                            r.y < here.y - 1.
                        }
                    })
                    .min_by(|(_, a), (_, b)| {
                        let distance = |r: &Box2| {
                            (r.y - here.y).abs() * 4.
                                + (r.x + r.w / 2. - here.x - here.w / 2.).abs()
                        };
                        distance(a).total_cmp(&distance(b))
                    })
                    .map_or(current, |(i, _)| i)
            }
            VK_PRIOR | VK_NEXT => {
                page.goal(
                    page.scroll
                        + if k == VK_NEXT {
                            height * 0.9
                        } else {
                            -height * 0.9
                        },
                    animations_enabled(),
                );
                page.schedule(self.h);
                return true;
            }
            VK_RETURN => {
                self.gallery_open(&format!("gallery:item:{current}"));
                return true;
            }
            VK_SPACE => current,
            _ => return false,
        };
        let tile = page.layout.tiles[index];
        page.goal(
            page.scroll.min(tile.y).max(tile.y + tile.h - height),
            animations_enabled(),
        );
        if ctrl && !shift && k != VK_SPACE {
            page.cursor = Some(index);
        } else {
            self.gallery_select(Some(index), ctrl, shift);
        }
        self.tabs[self.index].gallery.schedule(self.h);
        self.redraw();
        true
    }

    pub unsafe fn paint_gallery(&mut self, dc: HDC) {
        let body = self.body();
        let scale = self.scale;
        let width = (body.right - body.left) as f32 / scale - 48.;
        let height = (body.bottom - body.top) as f32 / scale;
        let animate = animations_enabled();
        let page = &mut self.tabs[self.index].gallery;
        page.rebuild(
            &self.gallery_library.entries,
            self.gallery_library.revision,
            width,
            height,
            animate,
        );
        let moving = page.sample();
        if moving {
            page.schedule(self.h);
        }
        let bg = if self.dark { 0x191919 } else { 0xffffff };
        let fg = if self.dark { 0xf2f2f2 } else { 0x191919 };
        let muted = if self.dark { 0xb9b9b9 } else { 0x646464 };
        paint::fill(dc, body, bg, 0);
        self.hits.retain(|(_, id)| !id.starts_with("gallery:"));
        self.hits.push((body, "gallery:background".into()));
        let saved = SaveDC(dc);
        IntersectClipRect(dc, body.left, body.top, body.right, body.bottom);
        let rect = |r: Box2, scroll: f32| RECT {
            left: body.left + (r.x * scale).round() as i32,
            top: body.top + ((r.y - scroll) * scale).round() as i32,
            right: body.left + ((r.x + r.w) * scale).round() as i32,
            bottom: body.top + ((r.y + r.h - scroll) * scale).round() as i32,
        };
        let mut visible = Vec::new();
        let mut prefetch = Vec::new();
        // Reuse one source DC for all tiles in this frame, including resampling.
        let source = CreateCompatibleDC(Some(dc));
        let first = if page.reflow.is_none() {
            page.layout
                .tiles
                .partition_point(|r| r.y + r.h < page.scroll - height * 0.5)
        } else {
            0
        };
        for index in first..page.layout.tiles.len() {
            let tile = page.tile(index);
            if page.reflow.is_none() && tile.y > page.scroll + height * 1.5 {
                break;
            }
            if tile.y + tile.h >= page.scroll && tile.y <= page.scroll + height {
                visible.push(index);
                let r = rect(tile, page.scroll);
                if RectVisible(dc, &r).as_bool() {
                    paint::fill(dc, r, if self.dark { 0x303030 } else { 0xe8e8e8 }, 0);
                    if !source.is_invalid() {
                        self.gallery_library.draw(
                            dc,
                            source,
                            index,
                            r,
                            page.reflow.is_some(),
                            animate,
                        );
                    }
                    if page.selected.contains(&index) {
                        let ink = if self.dark { 0xffc24c } else { 0xc06700 };
                        let edge = (2. * scale).round().max(1.) as i32;
                        for e in [
                            RECT {
                                bottom: r.top + edge,
                                ..r
                            },
                            RECT {
                                top: r.bottom - edge,
                                ..r
                            },
                            RECT {
                                right: r.left + edge,
                                ..r
                            },
                            RECT {
                                left: r.right - edge,
                                ..r
                            },
                        ] {
                            paint::fill(dc, e, ink, 0);
                        }
                    }
                }
                self.hits.push((r, format!("gallery:item:{index}")));
            } else if tile.y + tile.h >= page.scroll - height * 0.5
                && tile.y <= page.scroll + height * 1.5
            {
                prefetch.push(index);
            }
        }
        visible.extend(prefetch);
        DeleteDC(source);
        let requests: Vec<_> = visible
            .iter()
            .map(|index| {
                let tile = page.layout.tiles[*index];
                // Quantized sizes avoid another decode for every animation frame.
                let edge =
                    (((tile.w.max(tile.h) * scale / 64.).ceil() as i32) * 64).clamp(128, 512);
                (*index, edge)
            })
            .collect();
        self.gallery_library
            .prioritize(&requests, page.motion.is_some());
        self.gallery_library.trim();
        if animate && self.gallery_library.appearing() {
            page.schedule(self.h);
        }
        const MONTHS: [&str; 12] = [
            "Январь",
            "Февраль",
            "Март",
            "Апрель",
            "Май",
            "Июнь",
            "Июль",
            "Август",
            "Сентябрь",
            "Октябрь",
            "Ноябрь",
            "Декабрь",
        ];
        let mut years = Vec::new();
        for (index, group) in page.layout.groups.iter().enumerate() {
            if !years
                .iter()
                .any(|(_, year): &(usize, u16)| *year == group.year)
            {
                years.push((index, group.year));
            }
            let y = body.top + ((group.y - page.scroll) * scale).round() as i32;
            if y + (34. * scale) as i32 >= body.top && y < body.bottom {
                let r = RECT {
                    left: body.left + (16. * scale) as i32,
                    top: y,
                    right: body.right - (56. * scale) as i32,
                    bottom: y + (32. * scale) as i32,
                };
                let month = MONTHS
                    .get(group.month.saturating_sub(1) as usize)
                    .copied()
                    .unwrap_or("Без даты");
                paint::text(
                    dc,
                    r,
                    &format!("{month}, {}", group.year),
                    fg,
                    (14. * scale) as i32,
                    false,
                    true,
                );
            }
        }
        for (n, (index, year)) in years.iter().enumerate() {
            let y = body.top + (16. * scale) as i32 + (n as f32 * 28. * scale) as i32;
            if y + 24 > body.bottom {
                break;
            }
            let r = RECT {
                left: body.right - (48. * scale) as i32,
                top: y,
                right: body.right - (12. * scale) as i32,
                bottom: y + (24. * scale) as i32,
            };
            paint::text(
                dc,
                r,
                &year.to_string(),
                muted,
                (11. * scale) as i32,
                false,
                false,
            );
            self.hits.push((r, format!("gallery:year:{index}")));
        }
        if page.limit > 0. {
            let track = (body.bottom - body.top - 8).max(1);
            let thumb = ((height / page.layout.height * track as f32) as i32)
                .max((32. * scale) as i32)
                .min(track);
            page.travel = track - thumb;
            let y = body.top + 4 + (page.scroll / page.limit * page.travel as f32).round() as i32;
            page.thumb = RECT {
                left: body.right - (7. * scale) as i32,
                right: body.right - (3. * scale) as i32,
                top: y,
                bottom: y + thumb,
            };
            paint::fill(
                dc,
                page.thumb,
                if self.dark { 0x888888 } else { 0x777777 },
                (2. * scale) as i32,
            );
        }
        if self.gallery_library.entries.is_empty() {
            paint::text(
                dc,
                RECT {
                    left: body.left + (24. * scale) as i32,
                    top: body.top + (24. * scale) as i32,
                    ..body
                },
                if self.gallery_library.error {
                    "Не удалось загрузить коллекцию. Нажмите F5, чтобы повторить."
                } else if self.gallery_library.loaded {
                    "В коллекции пока нет изображений."
                } else {
                    "Загрузка коллекции…"
                },
                muted,
                (13. * scale) as i32,
                false,
                false,
            );
        }
        RestoreDC(dc, saved);
    }
}

pub unsafe fn menu(h: HWND, mut p: POINT, id: &str) {
    diagnostics::trace(format!("Gallery context: {id}"));
    let Some((browser, dark, selected)) = with(|a| {
        let index = id
            .strip_prefix("gallery:item:")
            .and_then(|s| s.parse::<usize>().ok());
        if let Some(i) = index {
            if !a.tab().gallery.selected.contains(&i) {
                a.gallery_select(Some(i), false, false);
            }
        }
        (a.tab().view.inner.clone(), a.dark, index.is_some())
    }) else {
        return;
    };
    ClientToScreen(h, &mut p);
    context::show(h, &browser, p, selected, dark, false);
    with(|a| {
        a.gallery_sync_selection();
        a.gallery_library.request(h, true);
        a.tick();
        a.redraw();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::*;

    fn fixture(count: usize) -> Vec<data::Entry> {
        (0..count)
            .map(|i| data::Entry {
                path: format!("image-{i}.png"),
                name: format!("image-{i}"),
                date: (count - i) as u64,
                year: 2026,
                month: 12,
                aspect: 1.5,
                stamp: (1, 1),
            })
            .collect()
    }

    #[test]
    fn changed_collection_preserves_visible_path_and_selection() {
        let mut entries = fixture(100);
        let mut page = Page::default();
        page.rebuild(&entries, 1, 800., 600., false);
        page.jump(1500.);
        page.selected = vec![20];
        page.cursor = Some(20);
        let index = page
            .layout
            .tiles
            .iter()
            .position(|r| r.y + r.h >= page.scroll)
            .unwrap();
        let path = entries[index].path.clone();
        let offset = page.layout.tiles[index].y - page.scroll;
        let mut added = fixture(4);
        for e in &mut added {
            e.path = format!("new-{}", e.path);
        }
        added.append(&mut entries);
        page.rebuild(&added, 2, 800., 600., false);
        let moved = added.iter().position(|e| e.path == path).unwrap();
        assert!((page.layout.tiles[moved].y - page.scroll - offset).abs() < 0.1);
        assert_eq!(page.selected, [24]);
        assert_eq!(page.cursor, Some(24));
    }

    #[test]
    fn taller_view_clamps_scroll_and_top_stays_at_top_on_insert() {
        let mut entries = fixture(30);
        let mut page = Page::default();
        page.rebuild(&entries, 1, 800., 200., false);
        page.jump(f32::MAX);
        page.rebuild(&entries, 1, 800., 1200., false);
        assert!(page.scroll <= page.limit);
        page.jump(0.);
        entries.insert(0, fixture(1).remove(0));
        page.rebuild(&entries, 2, 800., 1200., false);
        assert_eq!(page.scroll, 0.);
    }

    #[test]
    #[ignore = "read-only inspection of the live Gallery namespace"]
    fn live_gallery_namespace() {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let result = (|| -> Result<()> {
                let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(PATH), None)?;
                let entries: IEnumShellItems = item.BindToHandler(None, &BHID_EnumItems)?;
                let mut count = 0;
                loop {
                    let mut slot = [None];
                    if entries.Next(&mut slot, None).is_err() {
                        break;
                    }
                    let Some(item) = slot[0].take() else { break };
                    count += 1;
                    if count <= 3 {
                        println!(
                            "Gallery item: {:?}",
                            location::name(&item, SIGDN_FILESYSPATH)
                        );
                    }
                }
                println!("Gallery namespace entries: {count}");
                Ok(())
            })();
            CoUninitialize();
            result.unwrap();
        }
    }
}
