//! Filesystem tabs own their records, viewport, selection and search results.
//! Shell is used only for explicit native commands and virtual namespaces.
use super::*;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL},
    System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
};

mod input;
mod media;
pub mod model;
pub(crate) mod undo;
pub mod view;
pub const COMMAND: u32 = WM_APP + 50;
thread_local! { static COMMANDS: RefCell<std::collections::VecDeque<(String, POINT)>> = RefCell::new(Default::default()); }

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileFilter {
    column: folder_view::Column,
    value: String,
}

fn local_date(value: u64) -> Option<(u16, u16, u16, u16)> {
    if value == 0 {
        return None;
    }
    use windows::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        Storage::FileSystem::FileTimeToLocalFileTime,
        System::Time::FileTimeToSystemTime,
    };
    let utc = FILETIME {
        dwLowDateTime: value as u32,
        dwHighDateTime: (value >> 32) as u32,
    };
    let mut local_file = FILETIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        FileTimeToLocalFileTime(&utc, &mut local_file).ok()?;
        FileTimeToSystemTime(&local_file, &mut local).ok()?;
    }
    Some((local.wYear, local.wMonth, local.wDay, local.wDayOfWeek))
}

fn civil_day((year, month, day, _): (u16, u16, u16, u16)) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = i64::from(month);
    let day = i64::from(day);
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year
}

fn date_bucket(value: u64, today: (u16, u16, u16, u16)) -> &'static str {
    let Some(date) = local_date(value) else {
        return "none";
    };
    let day = civil_day(date);
    let now = civil_day(today);
    if day == now {
        return "today";
    }
    if day == now - 1 {
        return "yesterday";
    }
    let current_week = now - i64::from(today.3);
    let previous_week = current_week - 7;
    if day >= current_week {
        return "earlier-week";
    }
    if day >= previous_week {
        return "last-week";
    }
    if date.0 == today.0 && date.1 == today.1 {
        return "earlier-month";
    }
    let previous_month = if today.1 == 1 {
        (today.0 - 1, 12)
    } else {
        (today.0, today.1 - 1)
    };
    if (date.0, date.1) == previous_month {
        return "last-month";
    }
    if date.0 == today.0 {
        return "earlier-year";
    }
    if date.0 + 1 == today.0 {
        return "last-year";
    }
    "long-time-ago"
}

pub(crate) fn modified_group(entry: &model::Entry) -> (&'static str, &'static str) {
    let bucket = date_bucket(entry.modified, current_local_date());
    let label = match bucket {
        "none" => "Нет данных",
        "today" => "Сегодня",
        "yesterday" => "Вчера",
        "earlier-week" => "Ранее на этой неделе",
        "last-week" => "На прошлой неделе",
        "earlier-month" => "Ранее в этом месяце",
        "last-month" => "В прошлом месяце",
        "earlier-year" => "Ранее в этом году",
        "last-year" => "В прошлом году",
        _ => "Давным-давно",
    };
    (bucket, label)
}

fn current_local_date() -> (u16, u16, u16, u16) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs().saturating_add(11_644_473_600) * 10_000_000)
        .unwrap_or(0);
    local_date(now).unwrap_or((1970, 1, 1, 4))
}

fn size_bucket(entry: &model::Entry) -> &'static str {
    if entry.is_dir {
        return "none";
    }
    let value = entry.size;
    match value {
        0 => "empty",
        1..=16_383 => "tiny",
        16_384..=1_048_575 => "small",
        1_048_576..=134_217_727 => "medium",
        134_217_728..=1_073_741_823 => "large",
        1_073_741_824..=4_294_967_295 => "huge",
        _ => "gigantic",
    }
}

fn type_value(entry: &model::Entry) -> String {
    if !entry.metadata.type_text.is_empty() {
        entry.metadata.type_text.trim().to_lowercase()
    } else {
        view::kind(entry).to_lowercase()
    }
}

fn metadata_value(entry: &model::Entry, column: folder_view::Column) -> &str {
    match column {
        folder_view::Column::Status => &entry.metadata.status,
        folder_view::Column::Tags => &entry.metadata.tags,
        folder_view::Column::Title => &entry.metadata.title,
        folder_view::Column::Artists => &entry.metadata.artists,
        folder_view::Column::Album => &entry.metadata.album,
        folder_view::Column::Authors => &entry.metadata.authors,
        folder_view::Column::Categories => &entry.metadata.categories,
        _ => "",
    }
}

fn matches_filter(entry: &model::Entry, filter: &FileFilter) -> bool {
    match filter.column {
        folder_view::Column::Type => type_value(entry) == filter.value,
        folder_view::Column::Size => size_bucket(entry) == filter.value,
        folder_view::Column::DateModified => {
            date_bucket(entry.modified, current_local_date()) == filter.value
        }
        folder_view::Column::DateCreated => {
            date_bucket(entry.created, current_local_date()) == filter.value
        }
        _ => {
            let value = metadata_value(entry, filter.column);
            match filter.value.as_str() {
                "present" => !value.is_empty(),
                "none" => value.is_empty(),
                expected => value.to_lowercase().contains(expected),
            }
        }
    }
}

fn filter_options(entries: &[model::Entry], column: folder_view::Column) -> Vec<(String, String)> {
    let mut values = BTreeSet::new();
    match column {
        folder_view::Column::Type => {
            for entry in entries {
                values.insert(type_value(entry));
            }
        }
        folder_view::Column::Size => {
            values.extend(
                [
                    "none", "empty", "tiny", "small", "medium", "large", "huge", "gigantic",
                ]
                .into_iter()
                .map(str::to_owned),
            );
        }
        folder_view::Column::DateModified | folder_view::Column::DateCreated => {
            let today = current_local_date();
            for entry in entries {
                let timestamp = if column == folder_view::Column::DateModified {
                    entry.modified
                } else {
                    entry.created
                };
                values.insert(date_bucket(timestamp, today).to_owned());
            }
        }
        _ => {
            values.insert("present".into());
            values.insert("none".into());
            for entry in entries {
                let value = metadata_value(entry, column).trim();
                if !value.is_empty() {
                    values.insert(value.to_lowercase());
                }
            }
        }
    }
    values
        .into_iter()
        .take(64)
        .map(|value| {
            let label = match (column, value.as_str()) {
                (folder_view::Column::Type, "папка с файлами") => {
                    "Папка с файлами".into()
                }
                (folder_view::Column::Size, "none") => "Нет данных".into(),
                (folder_view::Column::Size, "empty") => "Пусто (0 байт)".into(),
                (folder_view::Column::Size, "tiny") => "Крошечные (0–16 КБ)".into(),
                (folder_view::Column::Size, "small") => "Маленькие (16 КБ–1 МБ)".into(),
                (folder_view::Column::Size, "medium") => "Средние (1–128 МБ)".into(),
                (folder_view::Column::Size, "large") => "Большие (128 МБ–1 ГБ)".into(),
                (folder_view::Column::Size, "huge") => "Огромные (1–4 ГБ)".into(),
                (folder_view::Column::Size, "gigantic") => "Гигантские (более 4 ГБ)".into(),
                (_, "none") => "Нет данных".into(),
                (_, "present") => "Есть данные".into(),
                (_, "today") => "Сегодня".into(),
                (_, "yesterday") => "Вчера".into(),
                (_, "earlier-week") => "Ранее на этой неделе".into(),
                (_, "last-week") => "На прошлой неделе".into(),
                (_, "earlier-month") => "Ранее в этом месяце".into(),
                (_, "last-month") => "В прошлом месяце".into(),
                (_, "earlier-year") => "Ранее в этом году".into(),
                (_, "last-year") => "В прошлом году".into(),
                (_, "long-time-ago") => "Давным-давно".into(),
                _ => value.clone(),
            };
            (value, label)
        })
        .collect()
}
pub(crate) fn detail_header_id(index: usize) -> usize {
    [0, 2, 3, 4].get(index).copied().unwrap_or(0)
}
pub unsafe fn post_command(owner: HWND, action: &str, point: POINT) {
    COMMANDS.with(|q| q.borrow_mut().push_back((action.into(), point)));
    PostMessageW(Some(owner), COMMAND, WPARAM(0), LPARAM(0));
}
pub unsafe fn dispatch(owner: HWND) {
    if let Some((action, point)) = COMMANDS.with(|q| q.borrow_mut().pop_front()) {
        if let Err(e) = command(owner, &action, point) {
            crate::diagnostics::trace(format!("Files: command failed: {e:?}"));
            with(|a| a.error(&e.to_string()));
        }
    }
}

/// Resolve drop targets without creating a view or changing navigation.
pub unsafe fn drop_folder(owner: HWND, mut point: POINT) -> Option<PathBuf> {
    ScreenToClient(owner, &mut point);
    with(|a| {
        if a.h != owner {
            return None;
        }
        if a.side_visible && inside(a.side_rect(), point) {
            return a.side.folder_at(point).map(PathBuf::from);
        }
        if !a.on_files() || !inside(a.body(), point) {
            return None;
        }
        let files = a.tab().files.as_ref()?;
        let hit = a.hit(point);
        if hit.starts_with("file:sort:") || hit.starts_with("file:resize:") {
            return None;
        }
        if let Some(index) = hit
            .strip_prefix("file:item:")
            .and_then(|n| n.parse::<usize>().ok())
        {
            let entry = files.model.entries.get(index)?;
            if entry.is_dir {
                return Some(entry.path.clone());
            }
        }
        // Search backgrounds have no physical destination. Folder results do.
        a.tab()
            .results
            .is_none()
            .then(|| files.model.root().to_path_buf())
    })
    .flatten()
}

pub struct State {
    pub model: model::Model,
    pub page: view::Page,
    pub header: usize,
    input: input::Input,
    started: std::time::Instant,
    first_batch: bool,
    complete: bool,
    restore: Option<(std::collections::HashSet<PathBuf>, Option<PathBuf>)>,
    filter: Option<FileFilter>,
    filter_source: Option<Arc<Vec<model::Entry>>>,
}

pub fn supports(path: &str) -> bool {
    !path.starts_with("shell:") && !path.starts_with("::") && Path::new(path).is_absolute()
}

pub fn title(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_owned())
}

pub fn crumbs(path: &str) -> Vec<(String, String)> {
    if path.starts_with(r"\\") {
        let mut current = PathBuf::new();
        let mut result = Vec::new();
        for part in Path::new(path).components() {
            current.push(part);
            let value = current.to_string_lossy().into_owned();
            result.push((title(&value), value));
        }
        result
    } else {
        crate::location::crumbs(path, &title(path))
    }
}

impl State {
    pub(crate) fn cancel_selection_restore(&mut self) {
        self.restore = None;
    }
    pub fn new(root: PathBuf, owner: HWND, search: bool, settings: options::Settings) -> Self {
        let mut model = model::Model::default();
        model.set_settings(settings);
        let mut page = view::Page::default();
        page.set_owner(owner);
        page.set_settings(settings);
        let downloads_root =
            !search && location::folder_category(&root.to_string_lossy()) == Some("downloads");
        if downloads_root {
            model.set_sort(model::SortKey::Modified, true);
            page.set_grouped(true);
        }
        if let Some(setting) = folder_view::load(&root.to_string_lossy()) {
            if setting.mode > 0 {
                page.set_mode(setting.mode, setting.size);
            }
        }
        page.set_details_columns(folder_view::load_columns(&root.to_string_lossy()));
        if search {
            model.begin_search(root, owner);
        } else {
            model.navigate(root, owner);
        }
        Self {
            model,
            page,
            header: 0,
            input: input::Input::default(),
            started: std::time::Instant::now(),
            first_batch: true,
            complete: false,
            restore: None,
            filter: None,
            filter_source: None,
        }
    }
    pub fn apply_settings(&mut self, owner: HWND, settings: options::Settings, search: bool) {
        if self.restore.is_none() {
            self.restore = Some((
                self.paths().into_iter().collect(),
                self.page
                    .cursor
                    .and_then(|i| self.model.entries.get(i))
                    .map(|e| e.path.clone()),
            ));
        }
        self.input.cancel();
        self.page.pause();
        let root = self.model.root().to_path_buf();
        self.model.set_settings(settings);
        self.page.set_settings(settings);
        self.filter = None;
        self.filter_source = None;
        if search {
            self.model.begin_search(root, owner);
        } else {
            self.model.navigate(root, owner);
        }
        self.page.selected.clear();
        self.page.cursor = None;
        self.page.invalidate_layout();
    }
    pub fn paths(&self) -> Vec<PathBuf> {
        self.page
            .selected
            .iter()
            .filter_map(|i| self.model.entries.get(*i))
            .map(|e| e.path.clone())
            .collect()
    }
    pub fn receive(&mut self) -> bool {
        // Keep row indices and the rectangle's original selection stable until
        // the pointer gesture ends. The bounded model queue retains updates.
        if self.input.active() || self.page.model_updates_frozen() || !self.model.has_updates() {
            return false;
        }
        let (selected, cursor) = self.restore.clone().unwrap_or_else(|| {
            (
                self.paths().into_iter().collect(),
                self.page
                    .cursor
                    .and_then(|i| self.model.entries.get(i))
                    .map(|e| e.path.clone()),
            )
        });
        if let Some(source) = self.filter_source.take() {
            self.model.entries = source;
        }
        if !self.model.receive() {
            self.apply_filter_view();
            return false;
        }
        self.apply_filter_view();
        self.page.invalidate_layout();
        if self.first_batch && !self.model.entries.is_empty() {
            crate::diagnostics::trace(format!(
                "Files: first batch {} entries in {:?}",
                self.model.entries.len(),
                self.started.elapsed()
            ));
            self.first_batch = false;
        }
        if !self.complete && !self.model.loading {
            crate::diagnostics::trace(format!(
                "Files: complete {} entries in {:?}",
                self.model.entries.len(),
                self.started.elapsed()
            ));
            self.complete = true;
        }
        if !selected.is_empty() {
            self.page.selected = self
                .model
                .entries
                .iter()
                .enumerate()
                .filter_map(|(i, e)| selected.contains(&e.path).then_some(i))
                .collect();
        } else {
            self.page.selected.clear();
        }
        self.page.selected.retain(|i| *i < self.model.entries.len());
        self.page.cursor =
            cursor.and_then(|path| self.model.entries.iter().position(|e| e.path == path));
        if !self.model.loading {
            self.restore = None;
        }
        true
    }

    fn apply_filter_view(&mut self) {
        let Some(filter) = &self.filter else {
            if let Some(source) = self.filter_source.take() {
                self.model.entries = source;
            }
            return;
        };
        let source = self
            .filter_source
            .get_or_insert_with(|| self.model.entries.clone());
        self.model.entries = Arc::new(
            source
                .iter()
                .filter(|entry| matches_filter(entry, filter))
                .cloned()
                .collect(),
        );
        self.page.selected.clear();
        self.page.cursor = None;
    }

    fn set_filter(&mut self, filter: Option<FileFilter>) {
        if filter.is_none() {
            self.filter = None;
            self.apply_filter_view();
            return;
        }
        self.filter = filter;
        self.apply_filter_view();
    }
    fn append_search(&mut self, entries: Vec<model::Entry>, complete: bool) {
        self.input.cancel();
        let (selected, cursor) = self.restore.clone().unwrap_or_else(|| {
            (
                self.paths().into_iter().collect(),
                self.page
                    .cursor
                    .and_then(|i| self.model.entries.get(i))
                    .map(|e| e.path.clone()),
            )
        });
        if let Some(source) = self.filter_source.take() {
            self.model.entries = source;
        }
        self.model.append_search(entries, complete);
        self.apply_filter_view();
        self.page.invalidate_layout();
        if selected.is_empty() {
            self.page.selected.clear();
        } else {
            self.page.selected = self
                .model
                .entries
                .iter()
                .enumerate()
                .filter_map(|(i, e)| selected.contains(&e.path).then_some(i))
                .collect();
        }
        self.page.cursor =
            cursor.and_then(|path| self.model.entries.iter().position(|e| e.path == path));
        if complete {
            self.restore = None;
        }
    }
    fn save(&self) {
        folder_view::save(
            &self.model.root().to_string_lossy(),
            folder_view::Setting {
                mode: self.page.mode,
                size: self.page.size,
            },
        );
        folder_view::save_columns(
            &self.model.root().to_string_lossy(),
            self.page.details_columns(),
        );
    }
}

impl App {
    pub(crate) fn files_pointer_active(&self) -> bool {
        self.tabs.iter().any(|t| {
            t.files
                .as_ref()
                .is_some_and(|f| f.input.active() || f.page.model_updates_frozen())
        })
    }
    pub fn on_files(&self) -> bool {
        self.tabs.get(self.index).is_some_and(|t| t.files.is_some())
    }
    pub unsafe fn files_pump(&mut self) {
        if !self.files_pointer_active() {
            if let Some(settings) = self.pending_options.take() {
                self.apply_options(settings);
            } else if self.pending_associations {
                self.apply_options(self.settings);
            }
        }
        let mut changed = false;
        let mut searching = false;
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            let Some(files) = &mut tab.files else {
                continue;
            };
            if files.input.active() || files.page.model_updates_frozen() {
                continue;
            }
            let mut update = files.receive();
            if let Some(search) = &mut tab.results {
                let hits = search.drain(512);
                let pending = search.is_pending();
                searching |= pending;
                if !hits.is_empty() || files.model.loading != pending {
                    files.append_search(
                        hits.into_iter()
                            .map(|e| model::Entry {
                                path: e.path,
                                name: e.name,
                                label: e.label,
                                is_dir: e.is_dir,
                                attributes: e.attributes,
                                size: e.size,
                                modified: e.modified,
                                created: 0,
                                metadata: model::Metadata::default(),
                            })
                            .collect(),
                        !pending,
                    );
                    update = true;
                }
            }
            changed |= update && i == self.index;
        }
        if searching {
            SetTimer(Some(self.h), 3, 16, None);
        } else {
            KillTimer(Some(self.h), 3);
        }
        if changed {
            self.tick();
            self.redraw();
        }
    }
    pub unsafe fn files_refresh(&mut self) {
        if self.tab().results.is_some() {
            self.go(self.tab().path.clone(), 2);
        } else if let Some(files) = &mut self.tabs[self.index].files {
            files.model.refresh();
        }
    }
    pub unsafe fn files_pause(&mut self) {
        KillTimer(Some(self.h), 12);
        for tab in &mut self.tabs {
            if let Some(files) = &mut tab.files {
                files.page.pause();
                files.input.cancel();
            }
        }
        PostMessageW(Some(self.h), model::READY, WPARAM(0), LPARAM(0));
    }
    /// Bracket DoDragDrop outside the App borrow. Its modal message loop must
    /// retain both the model and the geometry that supplied the drag paths.
    pub unsafe fn files_freeze_layout(&mut self, frozen: bool) {
        for tab in &mut self.tabs {
            if let Some(files) = &mut tab.files {
                files.page.set_external_layout_frozen(frozen);
            }
        }
        if !frozen {
            PostMessageW(Some(self.h), model::READY, WPARAM(0), LPARAM(0));
            InvalidateRect(Some(self.h), Some(&self.body()), false);
        }
    }
    pub unsafe fn files_wheel(&mut self, delta: i32, zoom: bool) {
        let Some(files) = &mut self.tabs[self.index].files else {
            return;
        };
        if zoom {
            files.page.zoom(delta);
            files.save();
        } else {
            if !files.page.wheel(delta) {
                return;
            }
        }
        self.details_mode = files.page.mode == 4;
        InvalidateRect(Some(self.h), Some(&self.body()), false);
    }
    pub unsafe fn files_select(&mut self, index: Option<usize>, ctrl: bool, shift: bool) {
        if let Some(files) = &mut self.tabs[self.index].files {
            files.restore = None;
            files
                .page
                .click(index, ctrl, shift, files.model.entries.len());
        }
        self.tick();
        InvalidateRect(Some(self.h), Some(&self.body()), false);
    }
    pub unsafe fn files_press(&mut self, point: POINT, ctrl: bool, shift: bool) -> bool {
        if !self.on_files() || !inside(self.body(), point) {
            return false;
        }
        let hit = self.hit(point);
        let index = hit.strip_prefix("file:item:").and_then(|n| n.parse().ok());
        if index.is_none() && hit != "file:background" {
            return false;
        }
        let files = self.tabs[self.index].files.as_mut().unwrap();
        files.restore = None;
        files.input.press(
            &mut files.page,
            point,
            index,
            ctrl,
            shift,
            files.model.entries.len(),
        );
        self.focus_area = FocusArea::Files;
        self.mouse = point;
        self.pressed = "file:gesture".into();
        SetFocus(Some(self.h));
        SetCapture(self.h);
        SetTimer(Some(self.h), 12, 60, None);
        self.tick();
        InvalidateRect(Some(self.h), Some(&self.body()), false);
        true
    }
    pub unsafe fn files_begin_resize(&mut self, point: POINT) -> bool {
        if !self.on_files() || !inside(self.body(), point) {
            return false;
        }
        let Some(index) = self
            .tabs
            .get(self.index)
            .and_then(|tab| tab.files.as_ref())
            .and_then(|files| files.page.details_resize_hit(point))
        else {
            return false;
        };
        let files = self.tabs[self.index].files.as_mut().unwrap();
        if !files.page.begin_details_resize(index, point) {
            return false;
        }
        self.focus_area = FocusArea::Files;
        self.mouse = point;
        self.pressed = "file:resize".into();
        SetCapture(self.h);
        true
    }
    pub unsafe fn files_resize(&mut self, point: POINT) -> bool {
        let Some(files) = self.tabs[self.index].files.as_mut() else {
            return false;
        };
        if !files.page.resize_details(point) {
            return false;
        }
        self.mouse = point;
        InvalidateRect(Some(self.h), Some(&self.body()), false);
        true
    }
    pub unsafe fn files_end_resize(&mut self) -> bool {
        let Some(files) = self.tabs[self.index].files.as_mut() else {
            return false;
        };
        if !files.page.end_details_resize() {
            return false;
        }
        files.save();
        InvalidateRect(Some(self.h), Some(&self.body()), false);
        true
    }
    pub unsafe fn files_press_right(&mut self, point: POINT) -> bool {
        if !self.on_files() || !inside(self.body(), point) {
            return false;
        }
        let Some(index) = self
            .hit(point)
            .strip_prefix("file:item:")
            .and_then(|n| n.parse().ok())
        else {
            return false;
        };
        let files = self.tabs[self.index].files.as_mut().unwrap();
        files
            .input
            .press_right(&mut files.page, point, index, files.model.entries.len());
        self.focus_area = FocusArea::Files;
        self.mouse = point;
        self.pressed = "file:gesture".into();
        SetFocus(Some(self.h));
        SetCapture(self.h);
        self.tick();
        InvalidateRect(Some(self.h), Some(&self.body()), false);
        true
    }
    pub unsafe fn files_move(&mut self, point: POINT) -> Option<(Vec<PathBuf>, bool)> {
        let Some(files) = self.tabs[self.index].files.as_mut() else {
            return None;
        };
        if !files.input.active() {
            return None;
        }
        self.mouse = point;
        match files.input.move_to(
            &mut files.page,
            point,
            (
                GetSystemMetrics(SM_CXDRAG).max(1),
                GetSystemMetrics(SM_CYDRAG).max(1),
            ),
            files.model.entries.len(),
        ) {
            input::Movement::Transfer { right } => {
                let paths = files.paths();
                self.pressed.clear();
                KillTimer(Some(self.h), 12);
                PostMessageW(Some(self.h), model::READY, WPARAM(0), LPARAM(0));
                Some((paths, right))
            }
            input::Movement::Changed => {
                self.tick();
                InvalidateRect(Some(self.h), Some(&self.body()), false);
                Some((Vec::new(), false))
            }
            input::Movement::Idle => Some((Vec::new(), false)),
        }
    }
    pub unsafe fn files_auto_scroll(&mut self) {
        let Some(files) = &mut self.tabs[self.index].files else {
            KillTimer(Some(self.h), 12);
            return;
        };
        if !files.input.active() {
            KillTimer(Some(self.h), 12);
            return;
        }
        if !files.input.rectangle() || !files.page.scroll_gesture(self.mouse) {
            return;
        }
        files.input.move_to(
            &mut files.page,
            self.mouse,
            (0, 0),
            files.model.entries.len(),
        );
        self.tick();
        InvalidateRect(Some(self.h), Some(&self.body()), false);
    }
    pub unsafe fn files_release(&mut self, point: POINT) -> bool {
        let Some(files) = &mut self.tabs[self.index].files else {
            return false;
        };
        if !files
            .input
            .finish_at(&mut files.page, point, files.model.entries.len())
        {
            return false;
        }
        KillTimer(Some(self.h), 12);
        PostMessageW(Some(self.h), model::READY, WPARAM(0), LPARAM(0));
        self.tick();
        InvalidateRect(Some(self.h), Some(&self.body()), false);
        true
    }
    pub unsafe fn files_cancel_gesture(&mut self) {
        if let Some(files) = &mut self.tabs[self.index].files {
            files.input.cancel();
        }
        KillTimer(Some(self.h), 12);
        PostMessageW(Some(self.h), model::READY, WPARAM(0), LPARAM(0));
    }
    pub unsafe fn files_open(&mut self, index: usize, new_tab: bool) {
        let entry = self
            .tab()
            .files
            .as_ref()
            .and_then(|f| f.model.entries.get(index))
            .cloned();
        if let Some(entry) = entry {
            if entry.is_dir {
                let path = entry.path.to_string_lossy().into_owned();
                if new_tab {
                    if let Err(e) = self.add(path) {
                        self.error(&e.to_string());
                    }
                } else {
                    self.go(path, 0);
                }
            } else {
                ShellExecuteW(
                    Some(self.h),
                    w!("open"),
                    &HSTRING::from(entry.path.to_string_lossy().as_ref()),
                    None,
                    None,
                    SW_SHOW,
                );
            }
        }
    }
    pub unsafe fn files_action(&mut self, id: &str) {
        if let Some(index) = id.strip_prefix("file:item:").and_then(|n| n.parse().ok()) {
            self.files_select(Some(index), down(VK_CONTROL), down(VK_SHIFT));
        } else if let Some(index) = id
            .strip_prefix("file:sort:")
            .and_then(|n| n.parse::<usize>().ok())
        {
            if let Some(files) = &mut self.tabs[self.index].files {
                let key = detail_sort_key(index);
                if key.is_none() {
                    return;
                }
                let key = key.unwrap();
                let (old, descending) = files.model.sort();
                if key != model::SortKey::Modified {
                    files.page.set_grouped(false);
                }
                files.model.set_sort(key, old == key && !descending);
                files.page.invalidate_layout();
            }
        } else if id == "file:background" {
            self.files_select(None, false, false);
        }
    }
    pub unsafe fn files_key(&mut self, key: VIRTUAL_KEY, ctrl: bool, shift: bool) -> bool {
        if key == VK_ESCAPE && self.tab().files.as_ref().is_some_and(|f| f.input.active()) {
            self.files_cancel_gesture();
            self.pressed.clear();
            KillTimer(Some(self.h), 12);
            ReleaseCapture();
            InvalidateRect(Some(self.h), Some(&self.body()), false);
            return true;
        }
        if key == VK_RETURN {
            if let Some(i) = self.tab().files.as_ref().and_then(|f| f.page.cursor) {
                self.files_open(i, false);
            }
            return true;
        }
        let handled = self.tabs[self.index].files.as_mut().is_some_and(|f| {
            let handled = f.page.key(key.0, ctrl, shift, f.model.entries.len());
            if handled {
                f.restore = None;
            }
            handled
        });
        if handled {
            self.tick();
            InvalidateRect(Some(self.h), Some(&self.body()), false);
        }
        handled
    }
    pub unsafe fn files_rename_target(&mut self, path: &str) -> Option<(RECT, String, bool)> {
        let files = self.tabs[self.index].files.as_mut()?;
        let index = files
            .model
            .entries
            .iter()
            .position(|e| e.path.to_string_lossy().eq_ignore_ascii_case(path))?;
        files.page.ensure_visible(index);
        let files = self.tab().files.as_ref()?;
        let rect = files.page.label_rect(index)?;
        let entry = &files.model.entries[index];
        Some((
            RECT {
                right: (rect.left + self.px(400)).min(rect.right),
                bottom: (rect.top + self.px(26)).min(rect.bottom),
                ..rect
            },
            entry.label.clone(),
            entry.is_dir,
        ))
    }
    pub unsafe fn paint_files(&mut self, dc: HDC) {
        let body = self.body();
        self.hits.retain(|(_, id)| !id.starts_with("file:"));
        let files = self.tabs[self.index].files.as_mut().unwrap();
        files.page.set_layout_frozen(files.input.active());
        files.page.set_model_loading(files.model.loading);
        let hits = files.page.paint(
            dc,
            body,
            &files.model.entries,
            self.scale,
            self.dark,
            self.accent,
            self.mouse,
            self.focus_area == FocusArea::Files,
        );
        self.hits.extend(hits);
        files
            .input
            .paint(&files.page, dc, body, self.dark, self.accent);
        if self.focus_area == FocusArea::Header {
            if let Some((rect, _)) = self
                .hits
                .iter()
                .find(|(_, id)| *id == format!("file:sort:{}", detail_header_id(files.header)))
            {
                DrawFocusRect(dc, rect);
            }
        }
        if files.model.entries.is_empty() && (files.model.loading || files.model.error.is_some()) {
            let message = files.model.error.as_deref().unwrap_or("Загрузка файлов…");
            let area = RECT {
                left: body.left + (24.0 * self.scale) as i32,
                top: body.top + (48.0 * self.scale) as i32,
                right: body.right - 20,
                bottom: body.top + (84.0 * self.scale) as i32,
            };
            paint::fill(dc, area, if self.dark { 0x191919 } else { 0xffffff }, 0);
            paint::text(
                dc,
                area,
                message,
                if self.dark { 0xbdbdbd } else { 0x555555 },
                (13.0 * self.scale) as i32,
                false,
                false,
            );
        }
    }
}

fn sort_key(index: usize) -> model::SortKey {
    match index {
        1 => model::SortKey::Modified,
        2 => model::SortKey::Type,
        3 => model::SortKey::Size,
        _ => model::SortKey::Name,
    }
}

fn detail_sort_key(index: usize) -> Option<model::SortKey> {
    match index {
        0 => Some(model::SortKey::Name),
        2 => Some(model::SortKey::Modified),
        3 => Some(model::SortKey::Type),
        4 => Some(model::SortKey::Size),
        _ => None,
    }
}

#[cfg(test)]
mod path_tests {
    use super::*;
    #[test]
    fn drive_and_unc_breadcrumbs_keep_absolute_targets() {
        for path in [r"C:\Users\Тест", r"\\server\share\folder"] {
            let parts = crumbs(path);
            assert!(!parts.is_empty());
            assert!(parts.iter().all(|(_, target)| {
                Path::new(target).is_absolute()
                    || target.starts_with("::{")
                    || target.starts_with("shell:")
            }));
            assert_eq!(parts.last().unwrap().1, path);
        }
        assert!(supports(r"C:\Users"));
        assert!(!supports(crate::HOME));
        assert!(!supports("shell:Downloads"));
        assert!(!supports("search-ms:query=needle"));
    }

    #[test]
    fn options_restart_restores_paths_after_partial_listing_and_search_batches() {
        use std::{
            sync::atomic::{AtomicUsize, Ordering},
            time::{Duration, Instant},
        };
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join("opencode").join(format!(
            "rustexplorer-options-state-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        for i in 0..600 {
            std::fs::write(
                root.join(format!("item-{i:04}.txt")),
                b"owned state fixture",
            )
            .unwrap();
        }
        let mut settings = options::Settings::default();
        settings.set(options::Key::HideExtensions, 0);
        let mut state = State::new(root.clone(), HWND::default(), false, settings);
        let wait = |state: &mut State| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while state.model.loading {
                state.receive();
                assert!(Instant::now() < deadline, "listing did not finish");
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        wait(&mut state);
        let selected = [root.join("item-0002.txt"), root.join("item-0599.txt")];
        for path in &selected {
            state.page.selected.insert(
                state
                    .model
                    .entries
                    .iter()
                    .position(|e| &e.path == path)
                    .unwrap(),
            );
        }
        state.page.cursor = Some(599);
        settings.set(options::Key::HideExtensions, 1);
        state.apply_settings(HWND::default(), settings, false);
        assert!(state.model.entries.is_empty());
        wait(&mut state);
        assert_eq!(state.paths(), selected);
        assert_eq!(
            state.model.entries[state.page.cursor.unwrap()].path,
            selected[1]
        );
        assert_eq!(state.model.entries[599].name, "item-0599.txt");
        assert_eq!(state.model.entries[599].label, "item-0599");
        let rows = state.model.entries.clone();
        state.apply_settings(HWND::default(), settings, true);
        state.append_search(vec![rows[2].clone()], false);
        assert_eq!(state.paths(), [selected[0].clone()]);
        assert!(state.restore.is_some());
        state.append_search(vec![rows[599].clone()], true);
        assert_eq!(state.paths(), selected);
        assert_eq!(
            state.model.entries[state.page.cursor.unwrap()].path,
            selected[1]
        );
        assert!(state.restore.is_none());
        drop(state);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn filter_entry(size: u64, is_dir: bool) -> model::Entry {
        model::Entry {
            path: PathBuf::from(r"C:\filter-fixture\item.bin"),
            name: "item.bin".into(),
            label: "item.bin".into(),
            is_dir,
            attributes: 0,
            size,
            modified: 0,
            created: 0,
            metadata: model::Metadata::default(),
        }
    }

    #[test]
    fn details_size_filter_uses_explorer_buckets_and_folder_no_data() {
        let cases = [
            (filter_entry(0, false), "empty"),
            (filter_entry(1, false), "tiny"),
            (filter_entry(16_383, false), "tiny"),
            (filter_entry(16_384, false), "small"),
            (filter_entry(1_048_575, false), "small"),
            (filter_entry(1_048_576, false), "medium"),
            (filter_entry(134_217_727, false), "medium"),
            (filter_entry(134_217_728, false), "large"),
            (filter_entry(1_073_741_823, false), "large"),
            (filter_entry(1_073_741_824, false), "huge"),
            (filter_entry(4_294_967_295, false), "huge"),
            (filter_entry(4_294_967_296, false), "gigantic"),
            (filter_entry(0, true), "none"),
        ];
        for (entry, expected) in cases {
            assert_eq!(size_bucket(&entry), expected);
        }
    }

    #[test]
    fn details_type_filter_prefers_shell_type_text_and_keeps_folder_fallback() {
        let mut document = filter_entry(1, false);
        document.metadata.type_text = "Текстовый документ".into();
        assert_eq!(type_value(&document), "текстовый документ");
        assert!(matches_filter(
            &document,
            &FileFilter {
                column: folder_view::Column::Type,
                value: "текстовый документ".into(),
            }
        ));

        let folder = filter_entry(0, true);
        assert_eq!(type_value(&folder), "папка с файлами");
        let options = filter_options(&[folder], folder_view::Column::Type);
        assert_eq!(
            options,
            vec![("папка с файлами".into(), "Папка с файлами".into())]
        );
    }
}

pub(crate) unsafe fn menu(owner: HWND, mut point: POINT, id: &str) {
    if id.starts_with("file:sort:") || id.starts_with("file:resize:") {
        ClientToScreen(owner, &mut point);
        details_menu(owner, point);
        return;
    }
    let snapshot = with(|a| {
        if !a.on_files() {
            return None;
        }
        if let Some(i) = id.strip_prefix("file:item:").and_then(|s| s.parse().ok()) {
            if !a.tab().files.as_ref()?.page.selected.contains(&i) {
                a.files_select(Some(i), false, false);
            }
        } else {
            a.files_select(None, false, false);
        }
        let files = a.tab().files.as_ref()?;
        Some((
            files.model.root().to_path_buf(),
            files.paths(),
            a.dark,
            a.tab().results.is_some(),
        ))
    })
    .flatten();
    let Some((root, paths, dark, search)) = snapshot else {
        return;
    };
    ClientToScreen(owner, &mut point);
    if let Err(e) = context::show_paths(owner, &root, &paths, point, dark, search) {
        with(|a| a.error(&e.to_string()));
    }
    // Directory notifications refresh actual changes. Dismissing a menu must
    // not discard a finished search or trigger a second directory traversal.
    with(|a| {
        a.tick();
        a.redraw();
    });
}

unsafe fn details_menu(owner: HWND, point: POINT) {
    let Some((columns, entries, dark)) = with(|a| {
        let files = a.tab().files.as_ref()?;
        Some((
            files.page.details_columns().to_vec(),
            files
                .filter_source
                .as_ref()
                .unwrap_or(&files.model.entries)
                .clone(),
            a.dark,
        ))
    })
    .flatten() else {
        return;
    };
    let mut rows = Vec::with_capacity(folder_view::Column::ALL.len() + 3);
    for column in folder_view::Column::ALL {
        let setting = columns.iter().find(|item| item.column == column);
        let mut item = row(&format!("column:{}", column as u8), column.label());
        item.checked = setting.is_some_and(|item| item.visible);
        rows.push(item);
    }
    rows.push(Default::default());
    rows.push(row("columns:size", "Размерить все столбцы по содержимому"));
    rows.push(row("columns:more", "Дополнительные параметры столбцов…"));
    let filter_columns = [
        folder_view::Column::Size,
        folder_view::Column::Type,
        folder_view::Column::DateModified,
        folder_view::Column::DateCreated,
        folder_view::Column::Authors,
        folder_view::Column::Categories,
        folder_view::Column::Tags,
        folder_view::Column::Title,
    ];
    let mut filter_rows = vec![row("filter:clear", "Сбросить фильтр")];
    for column in filter_columns {
        let children = filter_options(&entries, column)
            .into_iter()
            .map(|(value, label)| row(&format!("filter:{}:{value}", column as u8), &label))
            .collect();
        filter_rows.push(popup::Row {
            id: format!("filter-column:{}", column as u8),
            title: column.label().into(),
            submenu: true,
            children,
            ..Default::default()
        });
    }
    rows.push(popup::Row {
        id: "columns:filter".into(),
        title: "Фильтр".into(),
        submenu: true,
        children: filter_rows,
        ..Default::default()
    });
    let Some(action) = popup::toolbar(owner, point, &rows, dark, popup::Style::More) else {
        return;
    };
    if action == "columns:more" {
        details_customize(owner, point);
        return;
    }
    if action == "filter:clear" || action.starts_with("filter:") {
        details_apply_filter(&action);
        return;
    }
    with(|a| {
        let Some(files) = a.tabs[a.index].files.as_mut() else {
            return;
        };
        if let Some(value) = action.strip_prefix("column:") {
            let Ok(id) = value.parse::<u8>() else {
                return;
            };
            let Some(column) = folder_view::Column::from_id(id) else {
                return;
            };
            let visible = files
                .page
                .details_columns()
                .iter()
                .find(|item| item.column == column)
                .is_some_and(|item| item.visible);
            if column == folder_view::Column::Name && visible {
                return;
            }
            let mut next = files.page.details_columns().to_vec();
            if let Some(item) = next.iter_mut().find(|item| item.column == column) {
                item.visible = !visible;
            } else {
                next.push(folder_view::ColumnSetting {
                    column,
                    width: column.default_width(),
                    visible: true,
                });
            }
            files.page.set_details_columns(next);
            files.save();
        } else if action == "columns:size" {
            let entries = files.model.entries.clone();
            let mut next = files.page.details_columns().to_vec();
            for item in &mut next {
                let value_width = entries
                    .iter()
                    .map(|entry| match item.column {
                        folder_view::Column::Name => entry.label.len() as u16 * 8,
                        folder_view::Column::DateModified => 132,
                        folder_view::Column::Type => view::kind(&entry).len() as u16 * 8,
                        folder_view::Column::Size => view::bytes(entry.size).len() as u16 * 8,
                        _ => item.column.default_width() * 8,
                    })
                    .max()
                    .unwrap_or(0);
                item.width = item
                    .column
                    .label()
                    .len()
                    .saturating_mul(8)
                    .max(value_width as usize)
                    .saturating_add(28)
                    .clamp(48, 1200) as u16;
            }
            files.page.set_details_columns(next);
            files.save();
        }
        a.redraw();
    });
}

unsafe fn details_apply_filter(action: &str) {
    let Some(value) = action.strip_prefix("filter:") else {
        return;
    };
    let filter = if value == "clear" {
        None
    } else {
        let Some((column, value)) = value.split_once(':') else {
            return;
        };
        let Some(column) = column
            .parse::<u8>()
            .ok()
            .and_then(folder_view::Column::from_id)
        else {
            return;
        };
        Some(FileFilter {
            column,
            value: value.to_owned(),
        })
    };
    with(|a| {
        let Some(files) = a.tabs[a.index].files.as_mut() else {
            return;
        };
        files.set_filter(filter);
        files.save();
        a.redraw();
    });
}

unsafe fn details_customize(owner: HWND, point: POINT) {
    let Some((columns, dark)) = with(|a| {
        let files = a.tab().files.as_ref()?;
        Some((files.page.details_columns().to_vec(), a.dark))
    })
    .flatten() else {
        return;
    };
    let rows: Vec<_> = columns
        .iter()
        .enumerate()
        .map(|(index, setting)| popup::Row {
            id: format!("custom:{index}"),
            title: format!("{}  ({} px)", setting.column.label(), setting.width),
            submenu: true,
            children: vec![
                row(&format!("custom:{index}:up"), "Переместить выше"),
                row(&format!("custom:{index}:down"), "Переместить ниже"),
                row(&format!("custom:{index}:wider"), "Увеличить ширину"),
                row(&format!("custom:{index}:narrower"), "Уменьшить ширину"),
                row(
                    &format!("custom:{index}:toggle"),
                    if setting.visible {
                        "Скрыть столбец"
                    } else {
                        "Показать столбец"
                    },
                ),
            ],
            ..Default::default()
        })
        .collect();
    let Some(action) = popup::toolbar(owner, point, &rows, dark, popup::Style::More) else {
        return;
    };
    let Some(value) = action.strip_prefix("custom:") else {
        return;
    };
    let mut parts = value.split(':');
    let Some(index) = parts.next().and_then(|s| s.parse::<usize>().ok()) else {
        return;
    };
    let Some(operation) = parts.next() else {
        return;
    };
    with(|a| {
        let Some(files) = a.tabs[a.index].files.as_mut() else {
            return;
        };
        let mut next = files.page.details_columns().to_vec();
        if index >= next.len() {
            return;
        }
        match operation {
            "up" if index > 0 => next.swap(index, index - 1),
            "down" if index + 1 < next.len() => next.swap(index, index + 1),
            "wider" => next[index].width = next[index].width.saturating_add(16).min(1200),
            "narrower" => next[index].width = next[index].width.saturating_sub(16).max(48),
            "toggle" if next[index].column != folder_view::Column::Name => {
                next[index].visible = !next[index].visible
            }
            _ => return,
        }
        files.page.set_details_columns(next);
        files.save();
        a.redraw();
    });
}

fn row(id: &str, title: &str) -> popup::Row {
    popup::Row {
        id: id.into(),
        title: title.into(),
        ..Default::default()
    }
}

/// Run outside an App borrow: native file operations and popups pump messages.
pub(crate) unsafe fn command(owner: HWND, action: &str, point: POINT) -> Result<()> {
    crate::diagnostics::trace(format!("Files: command {action}"));
    let Some((root, paths, dark, mode, size, sorted, grouped)) = with(|a| {
        let f = a.tab().files.as_ref()?;
        Some((
            f.model.root().to_path_buf(),
            f.paths(),
            a.dark,
            f.page.mode,
            f.page.size,
            f.model.sort(),
            f.page.grouped(),
        ))
    })
    .flatten() else {
        crate::diagnostics::trace("Files: no command snapshot");
        return Ok(());
    };
    crate::diagnostics::trace(format!(
        "Files: command root {}, selection {}",
        root.display(),
        paths.len()
    ));
    let selected;
    let action = if matches!(action, "new" | "sort" | "view" | "more") {
        let (style, rows) = match action {
            "new" => (
                popup::Style::New,
                vec![row("mkdir", "Папку"), row("text", "Текстовый документ")],
            ),
            "sort" => {
                let mut rows: Vec<_> = ["Имя", "Дата изменения", "Тип", "Размер"]
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let mut r = row(&format!("sort:{i}"), name);
                        r.checked = sorted.0 == sort_key(i);
                        r
                    })
                    .collect();
                rows.push(Default::default());
                for (id, name, yes) in [
                    ("sort:ascending", "По возрастанию", !sorted.1),
                    ("sort:descending", "По убыванию", sorted.1),
                ] {
                    let mut r = row(id, name);
                    r.checked = yes;
                    rows.push(r);
                }
                let mut group = row("group:modified", "Группировать по дате изменения");
                group.checked = grouped;
                rows.push(Default::default());
                rows.push(group);
                rows.push(row("group:none", "Не группировать"));
                (popup::Style::Sort, rows)
            }
            "view" => {
                let modes = [
                    ("Огромные значки", 1, 256),
                    ("Крупные значки", 1, 96),
                    ("Обычные значки", 1, 48),
                    ("Мелкие значки", 2, 16),
                    ("Список", 3, 16),
                    ("Таблица", 4, 16),
                    ("Плитка", 6, 48),
                    ("Содержимое", 8, 32),
                ];
                let mut rows: Vec<_> = modes
                    .iter()
                    .enumerate()
                    .map(|(i, (name, m, s))| {
                        let mut r = row(&format!("mode:{i}"), name);
                        r.checked = mode == *m && (mode != 1 || size == *s);
                        r
                    })
                    .collect();
                rows.extend([
                    Default::default(),
                    row("panel", "Область сведений"),
                    row("preview", "Область просмотра"),
                ]);
                (popup::Style::View, rows)
            }
            _ => (
                popup::Style::More,
                vec![
                    row("undo", "Отменить"),
                    row("zip", "Сжать в ZIP-файл"),
                    row("copypath", "Скопировать путь"),
                    Default::default(),
                    row("selectall", "Выделить все"),
                    row("deselect", "Снять выделение"),
                    row("invert", "Обратить выделение"),
                    Default::default(),
                    row("properties", "Свойства"),
                    row("options", "Параметры"),
                ],
            ),
        };
        selected = popup::toolbar(owner, point, &rows, dark, style);
        let Some(id) = selected.as_deref() else {
            return Ok(());
        };
        id
    } else {
        action
    };
    if action.starts_with("sort:")
        || action.starts_with("group:")
        || action.starts_with("mode:")
        || matches!(
            action,
            "details"
                | "icons"
                | "selectall"
                | "deselect"
                | "invert"
                | "refresh"
                | "panel"
                | "preview"
                | "navigation"
        )
    {
        with(|a| {
            if matches!(action, "panel" | "preview" | "navigation") {
                a.action(action, POINT::default());
                return;
            }
            if action == "refresh" {
                a.files_refresh();
                return;
            }
            let Some(f) = a.tabs[a.index].files.as_mut() else {
                return;
            };
            if let Some(value) = action.strip_prefix("sort:") {
                let (old, desc) = f.model.sort();
                if let Ok(i) = value.parse::<usize>() {
                    let key = sort_key(i);
                    if key != model::SortKey::Modified {
                        f.page.set_grouped(false);
                    }
                    f.model.set_sort(key, desc);
                } else {
                    if old != model::SortKey::Modified {
                        f.page.set_grouped(false);
                    }
                    f.model.set_sort(old, value == "descending");
                }
                f.page.invalidate_layout();
            } else if let Some(value) = action.strip_prefix("group:") {
                let grouped = value == "modified";
                f.page.set_grouped(grouped);
                if grouped {
                    f.model.set_sort(model::SortKey::Modified, true);
                }
                f.save();
            } else if matches!(action, "selectall" | "deselect" | "invert") {
                f.restore = None;
                f.page.selected = (0..f.model.entries.len())
                    .filter(|i| match action {
                        "selectall" => true,
                        "invert" => !f.page.selected.contains(i),
                        _ => false,
                    })
                    .collect::<BTreeSet<_>>();
                f.page.cursor = f.page.selected.first().copied();
            } else {
                let modes = [
                    (1, 256),
                    (1, 96),
                    (1, 48),
                    (2, 16),
                    (3, 16),
                    (4, 16),
                    (6, 48),
                    (8, 32),
                ];
                let next = if action == "details" {
                    (4, 16)
                } else if action == "icons" {
                    (1, 96)
                } else {
                    action
                        .strip_prefix("mode:")
                        .and_then(|s| s.parse::<usize>().ok())
                        .and_then(|i| modes.get(i))
                        .copied()
                        .unwrap_or((4, 16))
                };
                f.page.set_mode(next.0, next.1);
                f.save();
            }
            a.tick();
            a.redraw();
        });
        return Ok(());
    }
    if action == "rename" {
        if paths.len() == 1 {
            return home::rename_path(owner, &paths[0].to_string_lossy());
        }
        return Ok(());
    }
    if action == "options" {
        preferences::open(owner)?;
        return Ok(());
    }
    if action == "undo" && undo::undo()? {
        with(|a| {
            a.files_refresh();
            a.tick();
            a.redraw();
        });
        return Ok(());
    }
    if matches!(action, "mkdir" | "text") {
        let folder: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(root.to_string_lossy().as_ref()), None)?;
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        op.SetOwnerWindow(owner)?;
        op.SetOperationFlags(FOF_RENAMEONCOLLISION | FOF_ALLOWUNDO | FOFX_ADDUNDORECORD)?;
        op.NewItem(
            &folder,
            if action == "mkdir" {
                FILE_ATTRIBUTE_DIRECTORY.0
            } else {
                FILE_ATTRIBUTE_NORMAL.0
            },
            &HSTRING::from(if action == "mkdir" {
                "Новая папка"
            } else {
                "Текстовый документ.txt"
            }),
            None,
            Some(&undo::tracker()),
        )?;
        op.PerformOperations()?;
    } else {
        let background = matches!(action, "paste" | "undo");
        crate::diagnostics::trace("Files: acquiring path context");
        let (cm, items) =
            context::path_context(owner, &root, if background { &[] } else { &paths })?;
        crate::diagnostics::trace("Files: path context acquired");
        if action == "zip" {
            if let Some(items) = items {
                return context::compress(&items, "zip", "zip");
            }
            return Ok(());
        }
        let menu = CreatePopupMenu()?;
        let result = (|| -> Result<()> {
            cm.QueryContextMenu(
                menu,
                0,
                1,
                0x7fff,
                if action == "copypath" {
                    CMF_EXTENDEDVERBS
                } else {
                    CMF_NORMAL
                },
            )
            .ok()?;
            let verb = match action {
                "copypath" => "copyaspath",
                "pin" => "pintohome",
                "unpin" => "unpinfromhome",
                "share" => "Windows.ModernShare",
                other => other,
            };
            let mut found = None;
            for pos in 0..GetMenuItemCount(Some(menu)).max(0) {
                let id = GetMenuItemID(menu, pos);
                if !(1..0x8000).contains(&id) {
                    continue;
                }
                let mut name = [0u16; 256];
                if cm
                    .GetCommandString(
                        id as usize - 1,
                        GCS_VERBW,
                        None,
                        windows::core::PSTR(name.as_mut_ptr().cast()),
                        name.len() as u32,
                    )
                    .is_ok()
                {
                    let len = name.iter().position(|n| *n == 0).unwrap_or(name.len());
                    if String::from_utf16_lossy(&name[..len]).eq_ignore_ascii_case(verb) {
                        found = Some(id);
                        break;
                    }
                }
            }
            if action == "undo" && found.is_none() {
                crate::diagnostics::trace("Files: undo not in background menu");
                return Err(windows::core::Error::from_hresult(E_NOTIMPL));
            }
            crate::diagnostics::trace(format!("Files: native command {verb}, id {found:?}"));
            let raw: Vec<u8> = verb.bytes().chain(Some(0)).collect();
            let mut command = CMINVOKECOMMANDINFO {
                cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                hwnd: owner,
                lpVerb: found.map_or(PCSTR(raw.as_ptr()), |id| {
                    PCSTR((id - 1) as usize as *const u8)
                }),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            let result = cm.InvokeCommand(&command);
            crate::diagnostics::trace(format!("Files: invoked {verb}: {result:?}"));
            if action == "share" && result.as_ref().is_err_and(|e| e.code() == E_INVALIDARG) {
                command.lpVerb = windows::core::s!("Windows.Share");
                return cm.InvokeCommand(&command);
            }
            result
        })();
        DestroyMenu(menu);
        result?;
    }
    with(|a| {
        if matches!(action, "mkdir" | "text" | "paste" | "undo" | "delete") {
            a.files_refresh();
        }
        a.tick();
        a.redraw();
    });
    Ok(())
}
