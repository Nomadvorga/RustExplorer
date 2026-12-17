use std::{cell::RefCell, collections::VecDeque, fs, os::windows::fs::MetadataExt};
use windows::Win32::System::SystemServices::SFGAO_FOLDER;
use windows::{
    core::{w, Interface, BSTR, HSTRING, PCWSTR},
    Win32::{
        Foundation::{COLORREF, POINT, RECT},
        Graphics::Gdi::*,
        Storage::FileSystem::GetLogicalDrives,
        System::Com::CoTaskMemFree,
        UI::{
            Input::KeyboardAndMouse::{
                VIRTUAL_KEY, VK_ADD, VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR,
                VK_RETURN, VK_RIGHT, VK_SPACE, VK_SUBTRACT, VK_UP,
            },
            Shell::*,
            WindowsAndMessaging::{CopyIcon, DestroyIcon, DrawIconEx, DI_NORMAL, HICON},
        },
    },
};

const HOME: &str = "::{679F85CB-0220-4080-B29B-5540CC05AAB6}";
const GALLERY: &str = "::{E88865EA-0E1C-4E20-9AA6-EDCD0212C87C}";
const PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
const NETWORK: &str = "::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}";
const LINUX: &str = "::{B2B4A4D1-2754-4140-A2EB-9A76D9D7CDC6}";

#[derive(Default)]
pub struct Icon(pub HICON);
// SHGetFileInfo gives us an owned, process-wide icon. Move ownership only.
unsafe impl Send for Icon {}
pub unsafe fn small_icon(path: &str) -> Icon {
    Icon(info(path).hIcon)
}
impl Drop for Icon {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DestroyIcon(self.0);
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct IconKey {
    path: String,
    metadata: Option<(u32, u64)>,
    customization: Option<(u32, u64, u64)>,
}

thread_local! {
    // The refresh worker retains one owned handle; snapshots own independent copies.
    // No borrowed handles or shared, thread-unsafe Icon ownership leave this cache.
    static ICONS: RefCell<VecDeque<(IconKey, Icon)>> = const { RefCell::new(VecDeque::new()) };
}

unsafe fn cached_icon(key: IconKey, load: impl FnOnce() -> Icon) -> Icon {
    let cached = ICONS.with(|cache| {
        let mut cache = cache.borrow_mut();
        let index = cache.iter().position(|(stored, _)| stored == &key)?;
        let entry = cache.remove(index)?;
        let copy = CopyIcon(entry.1 .0).ok().map(Icon);
        cache.push_back(entry);
        copy
    });
    if let Some(icon) = cached {
        return icon;
    }
    // Shell calls run without a RefCell borrow, including possible shell reentrancy.
    let icon = load();
    if !icon.0.is_invalid() {
        if let Ok(copy) = CopyIcon(icon.0) {
            ICONS.with(|cache| {
                let mut cache = cache.borrow_mut();
                // Discard older attributes for this path as well as evicting old paths.
                cache.retain(|(stored, _)| stored.path != key.path);
                while cache.len() >= 160 {
                    cache.pop_front();
                }
                cache.push_back((key, Icon(copy)));
            });
        }
    }
    icon
}

unsafe fn place_icon(path: &str) -> (Icon, Option<IconKey>) {
    let stamp = |metadata: fs::Metadata| {
        (
            metadata.file_attributes(),
            metadata.creation_time(),
            metadata.last_write_time(),
        )
    };
    let namespace = path.starts_with("::") || path.starts_with("shell:");
    let metadata = if namespace {
        None
    } else {
        // Ordinary child-file changes do not invalidate the folder's icon.
        fs::metadata(path)
            .ok()
            .map(|metadata| (metadata.file_attributes(), metadata.creation_time()))
    };
    if !namespace && metadata.is_none() {
        // Retry inaccessible/replaced folders instead of preserving an old icon.
        return (small_icon(path), None);
    }
    let key = IconKey {
        path: path_key(path),
        metadata,
        customization: if namespace {
            None
        } else {
            fs::metadata(std::path::Path::new(path).join("desktop.ini"))
                .ok()
                .map(stamp)
        },
    };
    (cached_icon(key.clone(), || small_icon(path)), Some(key))
}

unsafe fn info(path: &str) -> SHFILEINFOW {
    let mut result = SHFILEINFOW::default();
    let name = HSTRING::from(path);
    let mut pidl = std::ptr::null_mut();
    let mut flags = SHGFI_ICON | SHGFI_DISPLAYNAME | SHGFI_SMALLICON;
    let ptr = if path.starts_with("::") {
        if SHParseDisplayName(&name, None, &mut pidl, 0, None).is_err() {
            return result;
        }
        flags |= SHGFI_PIDL;
        PCWSTR(pidl.cast())
    } else {
        PCWSTR(name.as_ptr())
    };
    SHGetFileInfoW(
        ptr,
        Default::default(),
        Some(&mut result),
        std::mem::size_of::<SHFILEINFOW>() as u32,
        flags,
    );
    CoTaskMemFree(Some(pidl.cast()));
    result
}

struct Row {
    path: String,
    key: String,
    title: String,
    icon: Icon,
    icon_key: Option<IconKey>,
    depth: i32,
    pinned: bool,
    quick_access: bool,
    divider: bool,
    open: bool,
    attributes: Option<u32>,
}

impl Row {
    fn folder(path: String, title: String, depth: i32) -> Self {
        Self {
            key: path_key(&path),
            path,
            title,
            icon: Icon(HICON::default()),
            icon_key: None,
            depth,
            pinned: false,
            quick_access: false,
            divider: false,
            open: false,
            attributes: None,
        }
    }

    unsafe fn place(path: &str, title: &str) -> Self {
        let mut row = Self::folder(path.into(), title.into(), 0);
        row.attributes = fs::metadata(path).ok().map(|m| m.file_attributes());
        (row.icon, row.icon_key) = place_icon(path);
        row
    }

    fn expandable(&self) -> bool {
        !self.pinned
            && (self.path == PC || self.path == NETWORK || self.path == LINUX || self.depth > 0)
    }

    unsafe fn children(&self, settings: crate::options::Settings) -> Vec<Row> {
        if self.path == NETWORK || self.path == LINUX {
            return shell_folders(&self.path, false);
        }
        if self.path == PC {
            let drives = GetLogicalDrives();
            return (b'A'..=b'Z')
                .filter(|c| drives & (1 << (c - b'A')) != 0)
                .map(|c| {
                    let path = format!("{}:\\", c as char);
                    let data = info(&path);
                    let name = data.szDisplayName;
                    let len = name.iter().position(|&x| x == 0).unwrap_or(name.len());
                    let title = if len == 0 {
                        format!("Диск ({}:)", c as char)
                    } else {
                        String::from_utf16_lossy(&name[..len])
                    };
                    let mut row = Self::folder(path, title, 1);
                    row.icon = Icon(data.hIcon);
                    row
                })
                .collect();
        }
        let mut rows = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.path) {
            for entry in entries.flatten() {
                let Ok(meta) = entry.metadata() else { continue };
                if meta.is_dir() && settings.accepts(meta.file_attributes()) {
                    let mut row = Self::folder(
                        entry.path().to_string_lossy().into_owned(),
                        entry.file_name().to_string_lossy().into_owned(),
                        self.depth + 1,
                    );
                    row.attributes = Some(meta.file_attributes());
                    rows.push(row);
                }
            }
        }
        rows.sort_by_cached_key(|row| row.title.to_lowercase());
        rows
    }
}

#[derive(Default)]
pub struct Sidebar {
    settings: crate::options::Settings,
    rebuilt: bool,
    rows: Vec<Row>,
    folder: Icon,
    hits: Vec<(usize, RECT, RECT)>,
    scroll: i32,
    last_path: String,
    cursor: Option<(String, i32)>,
    limit: i32,
    page: i32,
    cap: i32,
    wheel_remainder: i32,
    track: RECT,
    thumb: RECT,
    grab: Option<i32>,
    pub expanded: bool,
    pub tip: Option<(RECT, String)>,
}

unsafe fn shell_folders(root: &str, pinned: bool) -> Vec<Row> {
    let Ok(home) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(root), None)
    else {
        return vec![];
    };
    let Ok(items) = home.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else {
        return vec![];
    };
    let mut pins = vec![];
    for _ in 0..128 {
        let mut slot = [None];
        if items.Next(&mut slot, None).is_err() {
            break;
        }
        let Some(item) = slot[0].take() else { break };
        if !item
            .GetAttributes(SFGAO_FOLDER)
            .is_ok_and(|v| v.contains(SFGAO_FOLDER))
        {
            continue;
        }
        let name = |kind| {
            let p = item.GetDisplayName(kind).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0.cast()));
            s
        };
        let (Some(path), Some(title)) = (
            name(SIGDN_FILESYSPATH).or_else(|| {
                if !pinned {
                    name(SIGDN_DESKTOPABSOLUTEPARSING)
                } else {
                    None
                }
            }),
            name(SIGDN_NORMALDISPLAY),
        ) else {
            continue;
        };
        if pinned
            && (path.to_ascii_lowercase().ends_with(".zip")
                || path.to_ascii_lowercase().ends_with(".7z"))
        {
            continue;
        }
        let mut row = Row::place(&path, &title);
        row.quick_access = pinned;
        row.depth = if pinned { 0 } else { 1 };
        row.divider = pinned && pins.is_empty();
        pins.push(row);
    }
    pins
}
impl Sidebar {
    pub fn with_settings(settings: crate::options::Settings) -> Self {
        Self {
            settings,
            ..Default::default()
        }
    }
    pub fn set_settings(
        &mut self,
        settings: crate::options::Settings,
    ) -> Option<Vec<(String, i32)>> {
        use crate::options::Key;
        let mut expanded = None;
        if [Key::ShowHidden, Key::ShowProtected]
            .iter()
            .any(|k| self.settings.value(*k) != settings.value(*k))
        {
            expanded = Some(
                self.rows
                    .iter()
                    .filter(|r| r.open)
                    .map(|r| (r.key.clone(), r.depth))
                    .collect(),
            );
            // Prune newly excluded branches immediately. The worker rebuilds
            // the same expanded paths to reveal newly admitted descendants.
            let mut excluded = None;
            self.rows.retain(|row| {
                if excluded.is_some_and(|depth| row.depth > depth) {
                    return false;
                }
                excluded = None;
                if row.attributes.is_some_and(|a| !settings.accepts(a)) {
                    excluded = Some(row.depth);
                    return false;
                }
                true
            });
            self.hits.clear();
        }
        self.settings = settings;
        expanded
    }
    pub unsafe fn rebuild_expanded(&mut self, paths: &[(String, i32)]) {
        self.rows.retain(|row| row.depth == 0);
        for row in &mut self.rows {
            row.open = false;
        }
        let mut index = 0;
        while index < self.rows.len() {
            let row = &self.rows[index];
            if row.expandable()
                && paths
                    .iter()
                    .any(|(key, depth)| *key == row.key && *depth == row.depth)
            {
                self.toggle(index);
            }
            index += 1;
        }
        self.rebuilt = true;
    }
    pub fn is_pinned(&self, path: &str) -> bool {
        let key = path_key(path);
        self.rows
            .iter()
            .any(|row| row.pinned && path_key(&row.path) == key)
    }
    pub fn refresh(&mut self, mut snapshot: Self) -> bool {
        if snapshot.settings != self.settings {
            return false;
        }
        if snapshot.rebuilt {
            self.rows = snapshot.rows;
            self.folder = snapshot.folder;
            self.hits.clear();
            return true;
        }
        if self.rows.is_empty() {
            *self = snapshot;
            return true;
        }
        let mut pins = Vec::new();
        let mut drives = Vec::new();
        for row in snapshot.rows.drain(..) {
            if row.quick_access {
                pins.push(row);
            } else if row.depth == 1 {
                drives.push(row);
            }
        }
        let pins_changed = !self
            .rows
            .iter()
            .filter(|r| r.quick_access)
            .map(|r| (&r.path, &r.title, r.pinned, &r.icon_key))
            .eq(pins
                .iter()
                .map(|r| (&r.path, &r.title, r.pinned, &r.icon_key)));
        let drives_changed = self
            .rows
            .iter()
            .position(|r| r.path == PC)
            .is_some_and(|pc| {
                !self.rows[pc + 1..]
                    .iter()
                    .take_while(|r| r.depth > 0)
                    .filter(|r| r.depth == 1)
                    .map(|r| (&r.path, &r.title))
                    .eq(drives.iter().map(|r| (&r.path, &r.title)))
                    && self.rows[pc].open
            });
        if pins_changed {
            self.rows.retain(|r| !r.quick_access);
            if let Some(i) = self.rows.iter().position(|r| r.path == PC) {
                self.rows.splice(i..i, pins);
            }
        }
        if drives_changed {
            if let Some(pc) = self.rows.iter().position(|r| r.path == PC) {
                let count = self.rows[pc + 1..]
                    .iter()
                    .take_while(|r| r.depth > 0)
                    .count();
                let mut old: VecDeque<_> = self.rows.drain(pc + 1..pc + 1 + count).collect();
                let mut branches = Vec::new();
                while let Some(root) = old.pop_front() {
                    let mut branch = vec![root];
                    while old.front().is_some_and(|r| r.depth > 1) {
                        branch.push(old.pop_front().unwrap());
                    }
                    branches.push(branch);
                }
                let mut replacement = Vec::new();
                for mut drive in drives {
                    if let Some(index) = branches.iter().position(|b| b[0].key == drive.key) {
                        let mut branch = branches.remove(index);
                        drive.open = branch[0].open;
                        branch[0] = drive;
                        replacement.extend(branch);
                    } else {
                        replacement.push(drive);
                    }
                }
                self.rows.splice(pc + 1..pc + 1, replacement);
            }
        }
        if pins_changed || drives_changed {
            self.hits.clear();
        }
        pins_changed || drives_changed
    }
    pub unsafe fn new(settings: crate::options::Settings) -> Self {
        let folder = cached_icon(
            IconKey {
                path: "stock:folder".into(),
                metadata: None,
                customization: None,
            },
            || {
                let mut stock = SHSTOCKICONINFO {
                    cbSize: std::mem::size_of::<SHSTOCKICONINFO>() as u32,
                    ..Default::default()
                };
                let _ = SHGetStockIconInfo(SIID_FOLDER, SHGSI_ICON, &mut stock);
                Icon(stock.hIcon)
            },
        );
        let mut rows = vec![Row::place(crate::HOME, "Главная")];
        let gallery = Row::place(GALLERY, "Галерея");
        if !gallery.icon.0.is_invalid() {
            rows.push(gallery);
        }
        let mut pins = quick_access().unwrap_or_else(|_| shell_folders(HOME, true));
        pins.retain(|row| {
            fs::metadata(&row.path).is_ok_and(|m| settings.accepts(m.file_attributes()))
        });
        rows.extend(pins);
        let mut pc = Row::place(PC, "Этот компьютер");
        pc.divider = true;
        pc.open = true;
        let drives = pc.children(settings);
        rows.push(pc);
        rows.extend(drives);
        rows.push(Row::place(NETWORK, "Сеть"));
        let linux = Row::place(LINUX, "Linux");
        if !linux.icon.0.is_invalid() {
            rows.push(linux);
        }
        Self {
            settings,
            rows,
            folder,
            hits: Vec::new(),
            ..Default::default()
        }
    }

    pub fn on_bar(&self, p: POINT) -> bool {
        self.limit > 0 && inside(self.track, p)
    }

    pub fn hover_key(&self, p: POINT) -> Option<(usize, bool)> {
        self.hits
            .iter()
            .find(|(_, r, _)| inside(*r, p))
            .map(|(index, _, arrow)| (*index, inside(*arrow, p)))
    }
    pub fn folder_at(&self, point: POINT) -> Option<&str> {
        if self.on_bar(point) {
            return None;
        }
        let (index, _, _) = self
            .hits
            .iter()
            .find(|(_, bounds, _)| inside(*bounds, point))?;
        let path = self.rows.get(*index)?.path.as_str();
        crate::files::supports(path).then_some(path)
    }
    // A divider belongs to the following item. That item starts at the
    // divider's slot and occupies two slots in the native tree's range.
    fn first_slot(&self, target: i32) -> i32 {
        let mut slot = 0;
        for row in &self.rows {
            if slot >= target {
                break;
            }
            slot += 1 + i32::from(row.divider);
        }
        slot
    }
    fn scroll_by(&mut self, delta: i32) {
        let current = self.first_slot(self.scroll);
        let mut target = (current + delta).clamp(0, self.limit);
        if delta < 0 && self.first_slot(target) == current {
            target = (target - 1).max(0);
        }
        self.scroll = self.first_slot(target).min(self.limit);
    }
    pub fn begin_scroll(&mut self, p: POINT) -> bool {
        if !self.on_bar(p) {
            return false;
        }
        let delta = if p.y < self.track.top + self.cap {
            -1
        } else if p.y >= self.track.bottom - self.cap {
            1
        } else if p.y < self.thumb.top {
            -self.page
        } else if p.y >= self.thumb.bottom {
            self.page
        } else {
            self.grab = Some(p.y - self.thumb.top);
            0
        };
        self.scroll_by(delta);
        true
    }
    pub fn drag_scroll(&mut self, p: POINT) -> bool {
        let Some(offset) = self.grab else {
            return false;
        };
        let top = self.track.top + self.cap;
        let travel = self.track.bottom - self.cap - top - (self.thumb.bottom - self.thumb.top);
        if travel > 0 {
            let position = (p.y - offset - top).clamp(0, travel);
            self.scroll = self
                .first_slot((position * self.limit + travel / 2) / travel)
                .min(self.limit);
        }
        true
    }
    pub fn end_scroll(&mut self) {
        self.grab = None;
    }
    pub unsafe fn click(&mut self, pt: POINT) -> Option<String> {
        if self.on_bar(pt) {
            return None;
        }
        let &(index, _, arrow) = self.hits.iter().find(|(_, r, _)| inside(*r, pt))?;
        let row = &self.rows[index];
        if !row.expandable() || !inside(arrow, pt) {
            return Some(row.path.clone());
        }
        self.toggle(index);
        None
    }

    unsafe fn toggle(&mut self, index: usize) {
        let row = &self.rows[index];
        if row.open {
            let count = self.rows[index + 1..]
                .iter()
                .take_while(|r| r.depth > row.depth)
                .count();
            self.rows.drain(index + 1..index + 1 + count);
            self.rows[index].open = false;
        } else {
            let children = row.children(self.settings);
            self.rows[index].open = !children.is_empty();
            self.rows.splice(index + 1..index + 1, children);
        }
        self.hits.clear();
    }

    fn selected(&self, current: &str) -> Option<usize> {
        self.rows.iter().position(|r| r.key == current).or_else(|| {
            self.rows
                .iter()
                .enumerate()
                .filter(|(_, r)| {
                    r.depth > 0
                        && current
                            .strip_prefix(&r.key)
                            .is_some_and(|rest| rest.starts_with('\\'))
                })
                .max_by_key(|(_, r)| r.key.len())
                .map(|(i, _)| i)
        })
    }

    fn cursor_index(&self) -> Option<usize> {
        let (key, depth) = self.cursor.as_ref()?;
        self.rows
            .iter()
            .position(|row| row.key == *key && row.depth == *depth)
    }

    fn move_cursor(&mut self, index: usize) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        self.cursor = Some((row.key.clone(), row.depth));
        let slot = (index + self.rows[..=index].iter().filter(|r| r.divider).count()) as i32;
        if slot < self.scroll {
            self.scroll = slot - i32::from(row.divider);
        } else if slot >= self.scroll + self.page {
            self.scroll = slot + 1 - self.page;
        }
    }

    pub fn focus(&mut self, path: &str) {
        self.move_cursor(self.selected(&path_key(path)).unwrap_or(0));
    }

    pub unsafe fn key(&mut self, key: VIRTUAL_KEY) -> Option<String> {
        let index = self
            .cursor_index()
            .or_else(|| self.selected(&self.last_path))
            .unwrap_or(0);
        let row = self.rows.get(index)?;
        let last = self.rows.len() - 1;
        let page = self.page.max(1) as usize;
        let target = match key {
            VK_HOME => 0,
            VK_END => last,
            VK_UP => index.saturating_sub(1),
            VK_DOWN => (index + 1).min(last),
            VK_PRIOR => index.saturating_sub(page),
            VK_NEXT => (index + page).min(last),
            VK_LEFT | VK_SUBTRACT if row.open => {
                self.toggle(index);
                return None;
            }
            VK_RIGHT | VK_ADD if row.expandable() && !row.open => {
                self.toggle(index);
                return None;
            }
            VK_LEFT => self.rows[..index]
                .iter()
                .rposition(|r| r.depth < row.depth)?,
            VK_RIGHT if row.open => index + 1,
            VK_RETURN | VK_SPACE => return Some(row.path.clone()),
            _ => return None,
        };
        self.move_cursor(target);
        None
    }

    pub unsafe fn wheel(&mut self, delta: i32) {
        self.wheel_remainder += delta;
        let steps = self.wheel_remainder / 120;
        self.wheel_remainder %= 120;
        let mut lines = 3u32;
        let _ = windows::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
            windows::Win32::UI::WindowsAndMessaging::SPI_GETWHEELSCROLLLINES,
            0,
            Some((&mut lines as *mut u32).cast()),
            Default::default(),
        );
        let lines = if lines == u32::MAX {
            self.page
        } else {
            lines.min(self.limit as u32) as i32
        };
        if steps != 0 && lines != 0 {
            self.scroll_by(-steps * lines);
        }
    }

    pub unsafe fn paint(
        &mut self,
        dc: HDC,
        r: RECT,
        scale: f32,
        dark: bool,
        path: &str,
        mouse: POINT,
        focused: bool,
    ) {
        self.hits.clear();
        self.tip = None;
        if r.right <= r.left || r.bottom <= r.top {
            return;
        }
        let px = |n: i32| (n as f32 * scale).round() as i32;
        let color = |light, night| COLORREF(if dark { night } else { light });
        let saved = SaveDC(dc);
        if saved == 0 {
            return;
        }
        IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
        SelectObject(dc, GetStockObject(NULL_PEN));
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SetBkMode(dc, TRANSPARENT);
        let font = |size, face: PCWSTR, quality| {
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
                quality,
                0,
                face,
            )
        };
        let ui = font(12, w!("Segoe UI"), CLEARTYPE_QUALITY);
        let symbols = font(11, w!("Segoe Fluent Icons"), ANTIALIASED_QUALITY);
        let pin_font = font(11, w!("Segoe Fluent Icons"), ANTIALIASED_QUALITY);
        let fill = |a: RECT, c, radius| {
            SetDCBrushColor(dc, c);
            if radius == 0 {
                FillRect(dc, &a, HBRUSH(GetStockObject(DC_BRUSH).0));
            } else {
                let _ = RoundRect(dc, a.left, a.top, a.right + 1, a.bottom + 1, radius, radius);
            }
        };
        let muted = color(0x666666, 0xbdbdbd);
        let line = color(0xe5e5e5, 0x383838);
        fill(r, color(0xfafafa, 0x131313), 0);
        fill(
            RECT {
                left: r.left + px(2),
                right: r.right - px(1),
                ..r
            },
            color(0xffffff, 0x191919),
            0,
        );
        fill(
            RECT {
                left: r.right - 1,
                ..r
            },
            color(0xfafafa, 0x131313),
            0,
        );
        let height = r.bottom - r.top;
        let row_height = px(32).max(1);
        let slots = (self.rows.len() + self.rows.iter().filter(|x| x.divider).count()) as i32;
        self.page = (height / row_height - 1).max(1);
        self.limit = (slots - self.page).max(0);
        self.cap = px(17).min((height - 1) / 2);
        self.scroll = self.scroll.min(self.limit);
        self.track = RECT {
            left: r.right - px(18),
            right: r.right - px(1),
            ..r
        };
        let gutter = if self.limit > 0 {
            fill(self.track, color(0xf9f9f9, 0x171717), 0);
            px(18)
        } else {
            px(1)
        };
        let current = path_key(path);
        let selected = self.selected(&current);
        if focused && self.cursor_index().is_none() {
            self.focus(path);
        }
        let cursor = focused.then(|| self.cursor_index()).flatten();
        if self.last_path != current && !self.rows.is_empty() {
            if let Some(i) = selected {
                let slot = (i + self.rows[..=i].iter().filter(|r| r.divider).count()) as i32;
                if slot < self.scroll {
                    self.scroll = slot;
                } else if self.last_path.is_empty() && self.rows[i].depth > 0 {
                    // Initially keep the start of Quick Access in reach on short windows.
                    let quick_start = self.rows.iter().position(|r| r.quick_access).unwrap_or(0);
                    self.scroll = (slot + 1 - self.page).clamp(0, quick_start as i32 + 2);
                } else if slot >= self.scroll + self.page {
                    self.scroll = slot + 1 - self.page;
                }
            }
            self.last_path = current;
        }
        self.scroll = self.first_slot(self.scroll).min(self.limit);
        let first = self.first_slot(self.scroll);
        let mut slot = 0;
        let mut y = r.top + if self.scroll == 0 { px(6) } else { 0 };
        for (index, row) in self.rows.iter().enumerate() {
            if y >= r.bottom {
                break;
            }
            if row.divider {
                if slot >= first {
                    fill(
                        RECT {
                            left: r.left + px(10),
                            right: r.right - gutter - px(8),
                            top: y + px(16),
                            bottom: y + px(16) + 1,
                        },
                        line,
                        0,
                    );
                    y += row_height;
                }
                slot += 1;
            }
            slot += 1;
            if slot <= first {
                continue;
            }
            let rect = RECT {
                left: r.left + px(2),
                right: r.right - gutter,
                top: y,
                bottom: y + row_height,
            };
            y = rect.bottom;
            if y <= r.top || rect.top >= r.bottom {
                continue;
            }
            let cy = rect.top + px(16);
            let x = (r.left + px(16 + row.depth * 8)).min((rect.right - px(85)).max(rect.left));
            let arrow = RECT {
                left: x - px(10),
                right: x + px(10),
                ..rect
            };
            let hit = RECT {
                top: rect.top.max(r.top),
                bottom: rect.bottom.min(r.bottom),
                ..rect
            };
            self.hits.push((index, hit, arrow));
            let hover = inside(hit, mouse) && !self.on_bar(mouse) && self.grab.is_none();
            let active = Some(index) == selected;
            if hover || active {
                fill(
                    RECT {
                        top: rect.top,
                        bottom: rect.bottom,
                        ..rect
                    },
                    if active {
                        color(0xebebeb, 0x333333)
                    } else {
                        color(0xf5f5f5, 0x323232)
                    },
                    px(3),
                );
            }
            if cursor == Some(index) {
                SetDCBrushColor(dc, color(0x303030, 0xc8c8c8));
                FrameRect(dc, &rect, HBRUSH(GetStockObject(DC_BRUSH).0));
            }
            SelectObject(dc, symbols.into());
            SetTextColor(dc, muted);
            let glyph = |mut area: RECT, code| {
                DrawTextW(
                    dc,
                    &mut [code],
                    &mut area,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            };
            if row.expandable() {
                glyph(arrow, if row.open { 0xe70d } else { 0xe76c });
            }
            if row.pinned {
                SelectObject(dc, pin_font.into());
                SetTextColor(dc, color(0x666666, 0xa6a095));
                let pin = RECT {
                    left: rect.right - px(18),
                    right: rect.right + px(2),
                    top: rect.top + px(1),
                    bottom: rect.bottom + px(1),
                };
                glyph(pin, 0xe841);
                glyph(pin, 0xe718);
            }
            let icon = if row.icon.0.is_invalid() {
                self.folder.0
            } else {
                row.icon.0
            };
            let _ = DrawIconEx(
                dc,
                x + px(18),
                cy - px(8),
                icon,
                px(16),
                px(16),
                0,
                None,
                DI_NORMAL,
            );
            SelectObject(dc, ui.into());
            SetTextColor(dc, color(0x1b1b1b, 0xffffff));
            let mut label = RECT {
                left: x + px(39),
                right: rect.right - px(if row.pinned { 16 } else { 6 }),
                ..rect
            };
            let mut title = row.title.encode_utf16().collect::<Vec<_>>();
            if title.is_empty() {
                continue;
            }
            if hover {
                let mut size = Default::default();
                GetTextExtentPoint32W(dc, &title, &mut size);
                if size.cx > label.right - label.left {
                    self.tip = Some((label, row.title.clone()));
                }
            }
            DrawTextW(
                dc,
                &mut title,
                &mut label,
                DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
            );
        }
        if self.limit > 0 {
            let cap = self.cap;
            let track = height - 2 * cap;
            let size = ((track * self.page + slots / 2) / slots)
                .max(px(24))
                .min(track);
            let top = r.top + cap + ((track - size) * self.scroll + self.limit / 2) / self.limit;
            let f = if self.grab.is_some() {
                1.
            } else if self.expanded {
                super::fraction("expand")
            } else {
                1. - super::fraction("shrink")
            };
            if f > 0. {
                fill(self.track, color(0xf8f8f8, 0x242424), 0);
                SelectObject(dc, symbols.into());
                SetTextColor(dc, muted);
                for (y, c) in [(r.top, 0xe96d), (r.bottom - cap, 0xe96e)] {
                    DrawTextW(
                        dc,
                        &mut [c],
                        &mut RECT {
                            top: y,
                            bottom: y + cap,
                            ..self.track
                        },
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }
            }
            self.thumb = RECT {
                top,
                bottom: top + size,
                ..self.track
            };
            let half = px(1) + (px(3) as f32 * f).round() as i32;
            let center = r.right - px(9);
            fill(
                RECT {
                    left: center - half,
                    right: center + half,
                    top,
                    bottom: top + size,
                },
                color(0x999999, 0x959595),
                half * 2,
            );
        }
        let _ = RestoreDC(dc, saved);
        let _ = DeleteObject(ui.into());
        let _ = DeleteObject(symbols.into());
        let _ = DeleteObject(pin_font.into());
    }
}

fn inside(r: RECT, pt: POINT) -> bool {
    (r.left..r.right).contains(&pt.x) && (r.top..r.bottom).contains(&pt.y)
}

fn path_key(path: &str) -> String {
    let key = path.trim_end_matches('\\').to_lowercase();
    match key.as_str() {
        "shell:mycomputerfolder" => PC.to_lowercase(),
        "shell:recyclebinfolder" => "::{645ff040-5081-101b-9f08-00aa002f954e}".into(),
        "shell:networkplacesfolder" => NETWORK.to_lowercase(),
        "shell:homefolder" => crate::HOME.to_lowercase(),
        "shell:quick access" => HOME.to_lowercase(),
        _ => key
            .strip_prefix("shell:::")
            .map(|id| format!("::{id}"))
            .unwrap_or(key),
    }
}

#[cfg(test)]
mod options_tests {
    use super::*;
    use crate::options::{Key, Settings};

    #[test]
    fn visibility_change_prunes_whole_branches_and_retains_expansion_paths() {
        let mut settings = Settings::default();
        settings.set(Key::ShowHidden, 1);
        settings.set(Key::ShowProtected, 1);
        let mut side = Sidebar::with_settings(settings);
        for (path, depth, attributes, open) in [
            (PC, 0, None, true),
            (r"C:\", 1, None, true),
            (r"C:\hidden", 2, Some(2), true),
            (r"C:\hidden\ordinary", 3, Some(0), false),
            (r"C:\visible", 2, Some(0), true),
            (r"C:\visible\system", 3, Some(4), false),
            (r"C:\protected", 2, Some(6), false),
        ] {
            let mut row = Row::folder(path.into(), path.into(), depth);
            row.attributes = attributes;
            row.open = open;
            side.rows.push(row);
        }
        settings.set(Key::ShowHidden, 0);
        let expanded = side.set_settings(settings).unwrap();
        assert_eq!(expanded.len(), 4);
        assert_eq!(
            side.rows
                .iter()
                .map(|r| r.path.as_str())
                .collect::<Vec<_>>(),
            [PC, r"C:\", r"C:\visible", r"C:\visible\system"]
        );
        assert!(side.rows[0].open && side.rows[1].open && side.rows[2].open);
        assert!(
            !side.refresh(Sidebar::with_settings(Settings::default())),
            "a stale worker snapshot cannot replace the new policy"
        );
        assert!(side.set_settings(settings).is_none());
    }
}
unsafe fn quick_access() -> windows::core::Result<Vec<Row>> {
    use windows::Win32::System::{Com::*, Variant::VARIANT};
    let app: IShellDispatch = CoCreateInstance(&Shell, None, CLSCTX_INPROC_SERVER)?;
    let items = app
        .NameSpace(&VARIANT::from(format!("shell:{HOME}").as_str()))?
        .Items()?;
    let mut rows = vec![];
    for i in 0..items.Count()? {
        let Ok(item) = items.Item(&VARIANT::from(i)) else {
            continue;
        };
        if !item.IsFolder().unwrap_or_default().as_bool() {
            continue;
        }
        let path = item.Path()?.to_string();
        if !std::path::Path::new(&path).is_dir() {
            continue;
        }
        let mut row = Row::place(&path, &item.Name()?.to_string());
        row.quick_access = true;
        row.pinned = item
            .cast::<FolderItem2>()
            .and_then(|i| i.ExtendedProperty(&BSTR::from("System.Home.IsPinned")))
            .is_ok_and(|mut value| {
                use windows::Win32::System::Variant::{VariantClear, VariantToBooleanWithDefault};
                let pinned = VariantToBooleanWithDefault(&value, false).as_bool();
                let _ = VariantClear(&mut value);
                pinned
            });
        row.divider = rows.is_empty();
        rows.push(row);
    }
    Ok(rows)
}
