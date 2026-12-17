use super::*;
use std::time::Instant;
pub(crate) mod accessibility;
mod data;
mod rename;
mod render;
pub use data::{Library, READY};
pub(crate) use rename::rename;
pub(crate) use rename::rename_path;

#[derive(Default)]
pub struct Page {
    section: usize,
    hide_folders: bool,
    hide_files: bool,
    filter: usize,
    scroll: f32,
    limit: f32,
    motion: Option<(Instant, f32, f32)>,
    thumb: RECT,
    drag: Option<(i32, f32)>,
    travel: i32,
    selected: Vec<String>,
    cursor: Option<String>,
    anchor: Option<String>,
    keyboard: bool,
    section_focus: Option<SectionFocus>,
    columns: usize,
    visible: Vec<(usize, i32)>,
}

#[derive(Clone, Copy, PartialEq)]
enum SectionFocus {
    Toggle,
    Tab(usize),
}

const TYPES: &[(&str, &[&str])] = &[
    ("Все типы файлов", &[]),
    ("Word", &["doc", "docx", "docm", "dot", "dotx", "dotm"]),
    (
        "Excel",
        &["xls", "xlsx", "xlsb", "xlsm", "xlt", "xltm", "xltx"],
    ),
    (
        "PowerPoint",
        &[
            "ppt", "pptx", "pptm", "pps", "ppsx", "ppsm", "pot", "potx", "potm",
        ],
    ),
    (
        "Изображения",
        &[
            "jpg", "jpeg", "png", "gif", "webp", "svg", "bmp", "heic", "tif", "ico",
        ],
    ),
    ("Видео", &["mp4", "mkv", "webm", "avi", "mov", "wmv"]),
    ("PDF", &["pdf"]),
];

impl Page {
    pub(crate) fn filter_index(&self) -> usize {
        self.filter
    }
    fn files_header(&self, folders: usize) -> i32 {
        let rows = if self.hide_folders || self.filter != 0 {
            0
        } else {
            folders.div_ceil(self.columns.max(1))
        };
        if self.filter != 0 {
            12
        } else if rows == 0 {
            52
        } else {
            54 + 60 * rows as i32
        }
    }
    fn matches(&self, e: &data::Entry) -> bool {
        let section = match self.section {
            1 => e.pinned && !e.shared,
            2 => e.shared,
            _ => !e.shared,
        };
        section
            && (self.filter == 0
                || e.path.rsplit_once('.').is_some_and(|(_, ext)| {
                    TYPES[self.filter]
                        .1
                        .iter()
                        .any(|t| ext.eq_ignore_ascii_case(t))
                }))
    }
    fn jump(&mut self, y: f32) {
        self.motion = None;
        self.scroll = y.clamp(0., self.limit);
    }
    fn sample(&mut self) -> bool {
        let Some((start, from, to)) = self.motion else {
            return false;
        };
        let ms = start.elapsed().as_secs_f32() * 1000.;
        // HomeScrollViewer: interpolate the measured positions in a 131 px step.
        const SAMPLES: [(f32, f32); 14] = [
            (0., 29.),
            (21., 44.),
            (36., 58.),
            (52., 71.),
            (68., 79.),
            (84., 90.),
            (99., 99.),
            (115., 107.),
            (131., 114.),
            (147., 119.),
            (165., 125.),
            (179., 127.),
            (194., 130.),
            (210., 131.),
        ];
        let progress = SAMPLES.windows(2).find(|w| ms < w[1].0).map_or(1., |w| {
            let (t0, y0) = w[0];
            let (t1, y1) = w[1];
            (y0 + (y1 - y0) * (ms - t0) / (t1 - t0)) / 131.
        });
        self.scroll = (from + (to - from) * progress).clamp(0., self.limit);
        if progress >= 1. {
            self.motion = None;
        }
        true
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

impl Tab {
    pub fn is_home(&self) -> bool {
        self.path.eq_ignore_ascii_case(HOME)
    }
    pub unsafe fn present(&self, h: HWND) {
        self.view.show(!self.custom_view());
        if self.custom_view() {
            SetFocus(Some(h));
        } else {
            self.view.focus();
        }
    }
    pub unsafe fn sync_selection(&mut self) {
        let Ok(view) = self.view.inner.GetCurrentView::<IFolderView2>() else {
            return;
        };
        let mut paths = vec![];
        let mut prev = -1;
        for _ in 0..view.ItemCount(SVGIO_SELECTION).unwrap_or(0) {
            let Ok(index) = view.GetSelectedItem(prev) else {
                break;
            };
            prev = index;
            if let Some(path) = view_path(&view, index) {
                paths.push(path);
            }
        }
        self.home.selected = paths;
    }
}

unsafe fn view_path(view: &IFolderView2, index: i32) -> Option<String> {
    let item = view.GetItem::<IShellItem>(index).ok()?;
    location::name(&item, SIGDN_FILESYSPATH)
        .or_else(|| location::name(&item, SIGDN_DESKTOPABSOLUTEPARSING))
}

impl App {
    pub(crate) fn home_item_count(&self) -> usize {
        let page = &self.tab().home;
        self.library
            .entries
            .iter()
            .filter(|e| {
                if e.folder {
                    page.filter == 0
                } else {
                    page.matches(e)
                }
            })
            .count()
    }
    pub fn on_home(&self) -> bool {
        self.tabs.get(self.index).is_some_and(Tab::is_home)
    }
    pub unsafe fn home_frame(&mut self) {
        if !self.on_home() || !self.tabs[self.index].home.sample() {
            KillTimer(Some(self.h), 8);
            return;
        }
        InvalidateRect(Some(self.h), Some(&self.body()), false);
    }
    pub unsafe fn wheel_home(&mut self, delta: i32) {
        let body = self.body();
        let page = &mut self.tabs[self.index].home;
        page.sample();
        let mut lines = 3u32;
        let _ = SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some((&mut lines as *mut u32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        let step = (lines as f32 * 0.05).min(1.) * (body.bottom - body.top) as f32 / self.scale;
        let goal = (page.motion.map_or(page.scroll, |m| m.2)
            - (step * delta as f32 / 120.).round())
        .clamp(0., page.limit);
        if animations_enabled() && goal != page.scroll && SetTimer(Some(self.h), 8, 10, None) != 0 {
            page.motion = Some((Instant::now(), page.scroll, goal));
            page.sample();
        } else {
            page.jump(goal)
        }
        InvalidateRect(Some(self.h), Some(&body), false);
    }
    pub unsafe fn home_press(&mut self, p: POINT) -> bool {
        if !self.on_home() || !inside(self.body(), p) {
            return false;
        }
        SetFocus(Some(self.h));
        self.focus_area = FocusArea::Files;
        let right = self.body().right;
        let page = &mut self.tabs[self.index].home;
        page.keyboard = false;
        page.section_focus = None;
        if page.limit <= 0. || p.x < right - (12. * self.scale) as i32 {
            return false;
        }
        if !(page.thumb.top..page.thumb.bottom).contains(&p.y) {
            let y = p.y - page.thumb.top - (page.thumb.bottom - page.thumb.top) / 2;
            page.jump(page.scroll + y as f32 * page.limit / page.travel.max(1) as f32);
        }
        page.drag = Some((p.y, page.scroll));
        SetCapture(self.h);
        self.redraw();
        true
    }
    pub unsafe fn home_selection_command(&mut self, action: &str) {
        let tab = &self.tabs[self.index];
        let Ok(view) = tab.view.inner.GetCurrentView::<IFolderView2>() else {
            return;
        };
        let page = &tab.home;
        let visible: Vec<_> = page
            .visible
            .iter()
            .filter_map(|(i, _)| self.library.entries.get(*i))
            .filter(|e| {
                action != "invert"
                    || !page
                        .selected
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(&e.path))
            })
            .collect();
        let _ = view.SelectItem(-1, SVSI_DESELECTOTHERS.0 as u32);
        if action != "deselect" {
            for i in 0..view.ItemCount(SVGIO_ALLVIEW).unwrap_or_default() {
                if view_path(&view, i)
                    .is_some_and(|path| visible.iter().any(|e| e.path.eq_ignore_ascii_case(&path)))
                {
                    let _ = view.SelectItem(i, SVSI_SELECT.0 as u32);
                }
            }
        }
        self.tick();
        self.redraw();
    }
    unsafe fn home_select(&mut self, index: Option<usize>, ctrl: bool, shift: bool) -> bool {
        let tab = &mut self.tabs[self.index];
        let Ok(view) = tab.view.inner.GetCurrentView::<IFolderView2>() else {
            return false;
        };
        let Some(entry) = index.and_then(|i| self.library.entries.get(i)) else {
            view.SelectItem(-1, SVSI_DESELECTOTHERS.0 as u32);
            tab.home.cursor = None;
            tab.home.anchor = None;
            self.tick();
            self.redraw();
            return true;
        };
        let mut targets = vec![entry.path.as_str()];
        if shift {
            let pos = |path: &str| {
                tab.home.visible.iter().position(|(i, _)| {
                    self.library
                        .entries
                        .get(*i)
                        .is_some_and(|e| e.path.eq_ignore_ascii_case(path))
                })
            };
            if let (Some(a), Some(b)) = (tab.home.anchor.as_deref().and_then(pos), pos(&entry.path))
            {
                targets = tab.home.visible[a.min(b)..=a.max(b)]
                    .iter()
                    .filter_map(|(i, _)| self.library.entries.get(*i).map(|e| e.path.as_str()))
                    .collect();
            }
        }
        let toggle = ctrl
            && !shift
            && tab
                .home
                .selected
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&entry.path));
        let candidates: Vec<_> = (0..view.ItemCount(SVGIO_ALLVIEW).unwrap_or_default())
            .filter_map(|i| view_path(&view, i).map(|path| (i, path)))
            .filter(|(_, path)| targets.iter().any(|s| s.eq_ignore_ascii_case(path)))
            // Home can expose one file in multiple groups. The painted page
            // represents a path once, so select only one backing row per path.
            // Deselect every duplicate when toggling an existing selection off.
            .fold(Vec::<(i32, String)>::new(), |mut rows, row| {
                if toggle
                    || !rows
                        .iter()
                        .any(|(_, path)| path.eq_ignore_ascii_case(&row.1))
                {
                    rows.push(row);
                }
                rows
            });
        // Shared entries may exist only in their own namespace. Never leave a
        // previous Home selection active when the requested item is unavailable.
        if !candidates
            .iter()
            .any(|(_, path)| path.eq_ignore_ascii_case(&entry.path))
        {
            let _ = view.SelectItem(-1, SVSI_DESELECTOTHERS.0 as u32);
            tab.home.selected.clear();
            tab.home.cursor = None;
            tab.home.anchor = None;
            self.tick();
            self.redraw();
            return false;
        }
        let mut found = false;
        let mut target_found = false;
        for (i, path) in candidates {
            let mut flags = if toggle {
                SVSI_DESELECT.0
            } else {
                SVSI_SELECT.0
            };
            if !found && !ctrl {
                flags |= SVSI_DESELECTOTHERS.0;
            }
            if path.eq_ignore_ascii_case(&entry.path) {
                flags |= SVSI_FOCUSED.0;
            }
            if view.SelectItem(i, flags as u32).is_ok() {
                found = true;
                target_found |= path.eq_ignore_ascii_case(&entry.path);
            }
        }
        if target_found {
            if !shift || tab.home.anchor.is_none() {
                tab.home.anchor = Some(entry.path.clone());
            }
            tab.home.cursor = Some(entry.path.clone());
        } else {
            let _ = view.SelectItem(-1, SVSI_DESELECTOTHERS.0 as u32);
            tab.home.selected.clear();
            tab.home.cursor = None;
            tab.home.anchor = None;
        }
        self.tick();
        self.redraw();
        target_found
    }
    pub unsafe fn home_open(&mut self, id: &str, middle: bool) {
        let Some(e) = id
            .strip_prefix("home:item:")
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|i| self.library.entries.get(i))
        else {
            return;
        };
        let path = e.path.clone();
        if e.folder {
            if middle {
                self.add(path);
            } else {
                self.go(path, 0)
            }
        } else if !middle {
            ShellExecuteW(
                Some(self.h),
                None,
                &HSTRING::from(&path),
                None,
                None,
                SW_SHOWNORMAL,
            );
        }
    }
    pub unsafe fn home_action(&mut self, id: &str) {
        let page = &mut self.tabs[self.index].home;
        let (key, i) = id
            .rsplit_once(':')
            .and_then(|(key, s)| Some((key, s.parse::<usize>().ok()?)))
            .unwrap_or((id, 0));
        match key {
            "home:folders" => page.hide_folders = !page.hide_folders,
            "home:files" => page.hide_files = !page.hide_files,
            "home:section" if i < 3 => {
                page.section = i;
                page.hide_files = false;
            }
            "home:filter" if i < TYPES.len() => {
                page.filter = i;
                page.jump(0.);
                page.section_focus = None;
            }
            "home:item" => {
                self.home_select(Some(i), down(VK_CONTROL), down(VK_SHIFT));
                return;
            }
            "home:location" => {
                if let Some(e) = self.library.entries.get(i) {
                    if let Some(parent) = location::parent(&e.path) {
                        self.go(parent, 0);
                    }
                }
                return;
            }
            "home:link" => {
                if let Some(e) = self.library.entries.get(i) {
                    menus::copy_text(self.h, &e.path);
                }
                return;
            }
            "home:background" => {}
            _ => return,
        }
        self.home_select(None, false, false);
    }
    pub unsafe fn home_key(&mut self, k: VIRTUAL_KEY, ctrl: bool, shift: bool) -> bool {
        if ctrl && k == VK_A {
            self.home_selection_command("selectall");
            return true;
        }
        let page = &self.tab().home;
        let height = (self.body().bottom - self.body().top) as f32 / self.scale;
        let current = page.cursor.as_ref().and_then(|s| {
            page.visible.iter().position(|(i, _)| {
                self.library
                    .entries
                    .get(*i)
                    .is_some_and(|e| e.path.eq_ignore_ascii_case(s))
            })
        });
        let n = page.visible.len();
        let pos = current.unwrap_or(0);
        let folders = if page.filter == 0 {
            page.visible
                .iter()
                .take_while(|(i, _)| self.library.entries.get(*i).is_some_and(|e| e.folder))
                .count()
        } else {
            0
        };
        let cols = page.columns.max(1);
        let section = page.section_focus;
        let focus = match (section, k) {
            (Some(SectionFocus::Toggle), VK_RIGHT) => Some(SectionFocus::Tab(page.section)),
            (Some(SectionFocus::Tab(0)), VK_LEFT) => Some(SectionFocus::Toggle),
            (Some(SectionFocus::Tab(i)), VK_LEFT) => Some(SectionFocus::Tab(i - 1)),
            (Some(SectionFocus::Tab(i)), VK_RIGHT) => Some(SectionFocus::Tab((i + 1).min(2))),
            (Some(f), VK_SPACE | VK_RETURN) => {
                let id = match f {
                    SectionFocus::Toggle => "home:files".into(),
                    SectionFocus::Tab(i) => format!("home:section:{i}"),
                };
                self.home_action(&id);
                return true;
            }
            (None, VK_DOWN) if current.is_some() && pos < folders && pos + cols >= folders => {
                Some(SectionFocus::Tab(page.section))
            }
            (None, VK_UP) if current.is_some() && pos == folders => {
                Some(SectionFocus::Tab(page.section))
            }
            (None, VK_DOWN) if current.is_none() && folders == 0 => {
                Some(SectionFocus::Tab(page.section))
            }
            _ => None,
        };
        if let Some(f) = focus {
            let header = page.files_header(folders) as f32;
            let top = page.scroll.min(header).max(header + 48. - height);
            self.home_select(None, false, false);
            let page = &mut self.tabs[self.index].home;
            page.jump(top);
            page.keyboard = true;
            page.section_focus = Some(f);
            return true;
        }
        let index = match k {
            VK_ESCAPE => {
                self.tabs[self.index].home.section_focus = None;
                self.redraw();
                return true;
            }
            VK_RETURN if current.is_some() => {
                self.home_open(&format!("home:item:{}", page.visible[pos].0), false);
                return true;
            }
            VK_HOME => 0,
            VK_END => {
                let bottom = page.limit;
                self.tabs[self.index].home.jump(bottom);
                self.redraw();
                return true;
            }
            VK_DOWN if section.is_some() && folders == n => return true,
            VK_DOWN if section.is_some() => folders,
            VK_UP if section.is_some() && folders == 0 => return true,
            VK_UP if section.is_some() => folders - 1,
            VK_DOWN if current.is_none() => 0,
            VK_DOWN if pos < folders => pos + cols,
            VK_DOWN => pos + 1,
            VK_UP if pos < folders => pos.saturating_sub(cols),
            VK_UP => pos.saturating_sub(1),
            VK_RIGHT if pos < folders => (pos + 1).min(folders - 1),
            VK_LEFT if pos < folders => pos.saturating_sub(1),
            VK_LEFT | VK_RIGHT => return true,
            VK_PRIOR | VK_NEXT => {
                let goal = page.scroll + if k == VK_NEXT { height } else { -height };
                self.tabs[self.index].home.jump(goal);
                self.redraw();
                return true;
            }
            VK_SPACE => pos,
            _ => return false,
        }
        .min(n.saturating_sub(1));
        if let Some(&(i, y)) = page.visible.get(index) {
            let row_height = if index < folders { 64. } else { 46. };
            let top = if k == VK_HOME {
                0.
            } else {
                page.scroll
                    .min(y as f32)
                    .max(y as f32 + row_height - height)
            };
            let page = &mut self.tabs[self.index].home;
            page.jump(top);
            page.section_focus = None;
            page.keyboard = true;
            if ctrl && !shift && k != VK_SPACE {
                page.cursor = self.library.entries.get(i).map(|e| e.path.clone());
                self.redraw();
            } else {
                self.home_select(Some(i), ctrl, shift);
            }
        }
        true
    }
}

pub unsafe fn menu(h: HWND, mut p: POINT, id: &str) {
    let Some((browser, dark, filter, selection)) = with(|a| {
        let index = id
            .strip_prefix("home:item:")
            .or_else(|| id.strip_prefix("home:more:"))
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|i| a.library.entries.get(*i).is_some());
        let selected = index
            .and_then(|i| a.library.entries.get(i))
            .is_some_and(|e| {
                a.tab()
                    .home
                    .selected
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(&e.path))
            });
        let selection = index.is_some() && (selected || a.home_select(index, false, false));
        (
            a.tab().view.inner.clone(),
            a.dark,
            a.tab().home.filter,
            selection,
        )
    }) else {
        return;
    };
    ClientToScreen(h, &mut p);
    if id == "filter" {
        let rows = TYPES
            .iter()
            .enumerate()
            .map(|(i, (title, _))| popup::Row {
                id: format!("home:filter:{i}"),
                title: title.to_string(),
                checked: filter == i,
                ..Default::default()
            })
            .collect::<Vec<_>>();
        if let Some(id) = popup::toolbar(h, p, &rows, dark, popup::Style::Filter) {
            with(|a| a.home_action(&id));
        }
    } else if selection || id == "home:background" {
        context::show(h, &browser, p, selection, dark, false);
    }
}
