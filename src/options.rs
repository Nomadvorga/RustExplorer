//! App-owned Folder Options. Nothing is enabled until its host hook is connected.
//! Call the modal dialog outside an App borrow: property sheets pump messages.
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    mem::size_of,
};
use windows::{
    core::{w, Error, Result, HRESULT, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{LibraryLoader::GetModuleHandleW, Registry::*},
        UI::{
            Controls::*, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, Shell::*,
            WindowsAndMessaging::*,
        },
    },
};

const COUNT: usize = 16;
const MAGIC: &[u8; 8] = b"REOPT001";
const OPTIONS_KEY: &str = r"Software\RustExplorer\Options";
const TEST_PREFIX: &str = r"Software\RustExplorer\OptionsTests\";
const ADVANCED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
const EXPLORER: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer");
const E_INVALID: HRESULT = HRESULT(0x8007000du32 as i32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    General,
    View,
    Search,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Key {
    Startup,
    NewWindow,
    SingleClick,
    UnderlineHover,
    ShowHidden,
    ShowProtected,
    HideExtensions,
    Compact,
    ItemCheckboxes,
    IconsOnly,
    FullPathTitle,
    StatusBar,
    ColorFiles,
    InfoTips,
    TypeAheadSearch,
    SearchSystemFolders,
}
const KEYS: [Key; COUNT] = [
    Key::Startup,
    Key::NewWindow,
    Key::SingleClick,
    Key::UnderlineHover,
    Key::ShowHidden,
    Key::ShowProtected,
    Key::HideExtensions,
    Key::Compact,
    Key::ItemCheckboxes,
    Key::IconsOnly,
    Key::FullPathTitle,
    Key::StatusBar,
    Key::ColorFiles,
    Key::InfoTips,
    Key::TypeAheadSearch,
    Key::SearchSystemFolders,
];
impl Key {
    pub fn tab(self) -> Tab {
        match self {
            Self::Startup | Self::NewWindow | Self::SingleClick | Self::UnderlineHover => {
                Tab::General
            }
            Self::SearchSystemFolders => Tab::Search,
            _ => Tab::View,
        }
    }
    fn maximum(self) -> u8 {
        if self == Self::Startup {
            2
        } else {
            1
        }
    }
}

/// Only advertise a key after the corresponding renderer/input/worker uses it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities(u64);
impl Capabilities {
    pub fn with(mut self, keys: &[Key]) -> Self {
        for key in keys {
            self.0 |= 1 << (*key as u8);
        }
        self
    }
    pub fn supports(self, key: Key) -> bool {
        self.0 & (1 << (key as u8)) != 0
            && (key != Key::UnderlineHover || self.0 & (1 << Key::SingleClick as u8) != 0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    values: [u8; COUNT],
}
impl Default for Settings {
    fn default() -> Self {
        // Restore Defaults means app factory values, not the user's current Explorer values.
        Self {
            values: [0, 0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 1, 0, 1, 0, 1],
        }
    }
}
impl Settings {
    pub fn value(self, key: Key) -> u8 {
        self.values[key as usize]
    }
    pub fn enabled(self, key: Key) -> bool {
        self.value(key) != 0
    }
    pub fn set(&mut self, key: Key, value: u8) -> bool {
        if value > key.maximum() {
            return false;
        }
        self.values[key as usize] = value;
        true
    }
    pub fn restore(&mut self, tab: Tab, capabilities: Capabilities) {
        let defaults = Self::default();
        for key in KEYS {
            if key.tab() == tab && capabilities.supports(key) {
                self.values[key as usize] = defaults.value(key);
            }
        }
    }
    /// Hidden and protected (hidden + system) are independent gates, as in Explorer.
    /// A system-only item is not a protected hidden item; a dot-name is not hidden.
    pub fn accepts(self, attributes: u32) -> bool {
        let hidden = attributes & 0x2 != 0;
        let protected = hidden && attributes & 0x4 != 0;
        (!hidden || self.enabled(Key::ShowHidden))
            && (!protected || self.enabled(Key::ShowProtected))
    }
    /// SearchSystemFolders controls descent, not permission to bypass visibility.
    /// The scanner must still exclude reparse directories and honor cancellation.
    pub fn search_descends(self, attributes: u32) -> bool {
        self.accepts(attributes)
            && (attributes & 0x4 == 0 || self.enabled(Key::SearchSystemFolders))
    }
    /// `name` is only a label; keep the original path/name for every file operation.
    pub fn display_name<'a>(self, name: &'a str, directory: bool, rule: ExtensionRule) -> &'a str {
        if directory || rule.always_show {
            return name;
        }
        if rule.never_show || (rule.registered && self.enabled(Key::HideExtensions)) {
            if let Some(dot) = extension_offset(name) {
                return &name[..dot];
            }
        }
        name
    }
    #[allow(dead_code)] // Reserved helpers for capabilities the host keeps disabled.
    pub fn startup_path(self) -> &'static str {
        match self.value(Key::Startup) {
            1 => "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
            2 => "shell:Downloads",
            _ => "::{F874310E-B6B7-47DC-BC84-B9E6B38F5903}",
        }
    }
    #[allow(dead_code)]
    pub fn underline(self, hovered: bool) -> bool {
        self.enabled(Key::SingleClick) && (!self.enabled(Key::UnderlineHover) || hovered)
    }
    /// Call on release after the host has ruled out a drag or checkbox gesture.
    /// Hover selection, hand cursor and double-click suppression are separate host hooks.
    #[allow(dead_code)]
    pub fn opens_on_click(self, clicks: u8, modified: bool, checkbox: bool, dragged: bool) -> bool {
        !modified
            && !checkbox
            && !dragged
            && clicks == if self.enabled(Key::SingleClick) { 1 } else { 2 }
    }
    /// Adjacent row origins; Compact item bounds are independently 22 px high.
    pub fn details_row_pitch_96(self) -> i32 {
        if self.enabled(Key::Compact) {
            21
        } else {
            28
        }
    }
    /// Add this once to a mode's minimum content height, before DPI scaling.
    #[allow(dead_code)]
    pub fn item_gap_96(self) -> i32 {
        if self.enabled(Key::Compact) {
            0
        } else {
            8
        }
    }
    pub fn checkbox_gutter_96(self) -> i32 {
        if self.enabled(Key::ItemCheckboxes) {
            24
        } else {
            0
        }
    }
    pub fn checkbox_rect(self, item: RECT, scale: f32) -> Option<RECT> {
        if !self.enabled(Key::ItemCheckboxes) || !scale.is_finite() || scale <= 0. {
            return None;
        }
        let inset = (4. * scale).round().max(1.) as i32;
        let edge = (16. * scale).round().max(1.) as i32;
        let left = item.left.saturating_add(inset);
        let top = item
            .top
            .saturating_add(inset.min((item.bottom - item.top - edge).max(0) / 2));
        let rect = RECT {
            left,
            top,
            right: left.saturating_add(edge),
            bottom: top.saturating_add(edge),
        };
        (rect.right <= item.right && rect.bottom <= item.bottom).then_some(rect)
    }
    /// Return a Win32 COLORREF. Encryption takes precedence when both bits are present.
    #[allow(dead_code)]
    pub fn filename_color(self, attributes: u32, ordinary: u32) -> u32 {
        if !self.enabled(Key::ColorFiles) {
            ordinary
        } else if attributes & 0x4000 != 0 {
            0x008000
        } else if attributes & 0x800 != 0 {
            0xff0000
        } else {
            ordinary
        }
    }
    /// Read Windows preferences only; no Shell bags or Explorer registry values are written.
    pub fn from_windows() -> Self {
        let mut result = Self::default();
        unsafe {
            let mut state = SHELLSTATEA::default();
            SHGetSetSettings(
                Some(&mut state),
                SSF_SHOWALLOBJECTS
                    | SSF_SHOWEXTENSIONS
                    | SSF_SHOWSUPERHIDDEN
                    | SSF_SHOWCOMPCOLOR
                    | SSF_DOUBLECLICKINWEBVIEW
                    | SSF_SHOWINFOTIP
                    | SSF_AUTOCHECKSELECT
                    | SSF_ICONSONLY
                    | SSF_SHOWSTATUSBAR,
                false,
            );
            let first = state._bitfield1 as u32;
            let second = state._bitfield2 as u32;
            for (key, bit, flags) in [
                (Key::SingleClick, 5, first),
                (Key::ShowHidden, 0, first),
                (Key::ShowProtected, 15, first),
                (Key::ColorFiles, 4, first),
                (Key::InfoTips, 11, first),
                (Key::ItemCheckboxes, 3, second),
                (Key::IconsOnly, 4, second),
                (Key::StatusBar, 6, second),
            ] {
                let value = flags & (1 << bit) != 0;
                result.set(
                    key,
                    u8::from(if key == Key::SingleClick {
                        !value
                    } else {
                        value
                    }),
                );
            }
            result.set(Key::HideExtensions, u8::from(first & 2 == 0));
            let mut cabinet = CABINETSTATE::default();
            if ReadCabinetState(&mut cabinet, size_of::<CABINETSTATE>() as i32).as_bool() {
                result.set(Key::NewWindow, u8::from(cabinet._bitfield & 0x20 != 0));
                result.set(Key::FullPathTitle, u8::from(cabinet._bitfield & 1 != 0));
            }
            for (key, path, name, invert) in [
                (Key::ShowHidden, ADVANCED, w!("Hidden"), false),
                (Key::ShowProtected, ADVANCED, w!("ShowSuperHidden"), false),
                (Key::HideExtensions, ADVANCED, w!("HideFileExt"), false),
                (Key::Compact, ADVANCED, w!("UseCompactMode"), false),
                (Key::ItemCheckboxes, ADVANCED, w!("AutoCheckSelect"), false),
                (Key::IconsOnly, ADVANCED, w!("IconsOnly"), false),
                (Key::StatusBar, ADVANCED, w!("ShowStatusBar"), false),
                (
                    Key::ColorFiles,
                    ADVANCED,
                    w!("ShowEncryptCompressedColor"),
                    false,
                ),
                (Key::InfoTips, ADVANCED, w!("ShowInfoTip"), false),
                (Key::TypeAheadSearch, ADVANCED, w!("TypeAhead"), false),
                (
                    Key::FullPathTitle,
                    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\CabinetState"),
                    w!("FullPath"),
                    false,
                ),
            ] {
                if let Some(value) = read_dword(HKEY_CURRENT_USER, path, name) {
                    let enabled = if key == Key::ShowHidden {
                        value == 1
                    } else {
                        value != 0
                    };
                    result.set(key, u8::from(enabled != invert));
                }
            }
            if let Some(value) = read_dword(HKEY_CURRENT_USER, EXPLORER, w!("IconUnderline")) {
                result.set(Key::UnderlineHover, u8::from(value == 2));
            }
            if let Some(value) = read_dword(HKEY_CURRENT_USER, ADVANCED, w!("LaunchTo")) {
                result.set(
                    Key::Startup,
                    match value {
                        1 => 1,
                        3 => 2,
                        _ => 0,
                    },
                );
            }
        }
        result
    }
}

fn extension_offset(name: &str) -> Option<usize> {
    name.rfind('.')
        .filter(|dot| *dot > 0 && *dot + 1 < name.len())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExtensionRule {
    pub registered: bool,
    pub never_show: bool,
    pub always_show: bool,
}
/// Resolve on the enumeration/media worker, never from paint/hit-test/accessibility.
/// Recreate on association changes; one cached lookup per distinct extension.
#[derive(Default)]
pub struct ExtensionCache(HashMap<String, ExtensionRule>);
impl ExtensionCache {
    pub fn resolve(&mut self, name: &str) -> ExtensionRule {
        let Some(dot) = extension_offset(name) else {
            return ExtensionRule::default();
        };
        let extension = name[dot..].to_lowercase();
        *self.0.entry(extension.clone()).or_insert_with(|| unsafe {
            let mut buffer = [0u16; 4096];
            let mut length = buffer.len() as u32;
            if AssocQueryStringW(
                ASSOCF_INIT_IGNOREUNKNOWN,
                ASSOCSTR_PROGID,
                &HSTRING::from(extension),
                PCWSTR::null(),
                Some(PWSTR(buffer.as_mut_ptr())),
                &mut length,
            )
            .is_err()
                || length < 2
                || length as usize > buffer.len()
            {
                return ExtensionRule::default();
            }
            let class = HSTRING::from_wide(&buffer[..length as usize - 1]);
            ExtensionRule {
                registered: true,
                never_show: registry_has_value(HKEY_CLASSES_ROOT, &class, w!("NeverShowExt")),
                always_show: registry_has_value(HKEY_CLASSES_ROOT, &class, w!("AlwaysShowExt")),
            }
        })
    }
}

unsafe fn read_dword(root: HKEY, path: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut bytes = 4;
    (RegGetValueW(
        root,
        path,
        name,
        RRF_RT_REG_DWORD,
        None,
        Some((&mut value as *mut u32).cast()),
        Some(&mut bytes),
    ) == ERROR_SUCCESS)
        .then_some(value)
}
unsafe fn registry_has_value(root: HKEY, path: &HSTRING, name: PCWSTR) -> bool {
    let mut bytes = 0;
    RegGetValueW(root, path, name, RRF_RT_ANY, None, None, Some(&mut bytes)) == ERROR_SUCCESS
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    pub visibility: bool,
    pub labels: bool,
    pub layout: bool,
    pub selection: bool,
    pub media: bool,
    pub chrome: bool,
    pub input: bool,
    pub search: bool,
    pub startup: bool,
}
impl Effects {
    pub fn between(before: Settings, after: Settings) -> Self {
        let changed = |keys: &[Key]| {
            keys.iter()
                .any(|key| before.value(*key) != after.value(*key))
        };
        Self {
            visibility: changed(&[Key::ShowHidden, Key::ShowProtected]),
            labels: changed(&[
                Key::HideExtensions,
                Key::ColorFiles,
                Key::SingleClick,
                Key::UnderlineHover,
            ]),
            layout: changed(&[Key::Compact, Key::ItemCheckboxes, Key::StatusBar]),
            selection: changed(&[Key::ItemCheckboxes]),
            media: changed(&[Key::IconsOnly]),
            chrome: changed(&[Key::FullPathTitle, Key::StatusBar, Key::InfoTips]),
            input: changed(&[
                Key::SingleClick,
                Key::UnderlineHover,
                Key::NewWindow,
                Key::TypeAheadSearch,
            ]),
            search: changed(&[
                Key::ShowHidden,
                Key::ShowProtected,
                Key::SearchSystemFolders,
            ]),
            startup: changed(&[Key::Startup]),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Overrides {
    mask: u64,
    values: [u8; COUNT],
}
impl Overrides {
    fn encode(self) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        bytes.extend(self.mask.to_le_bytes());
        bytes.extend(self.values);
        bytes
    }
    fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 16 + COUNT || &bytes[..8] != MAGIC {
            return None;
        }
        let mask = u64::from_le_bytes(bytes[8..16].try_into().ok()?);
        if mask >> COUNT != 0 {
            return None;
        }
        let values: [u8; COUNT] = bytes[16..].try_into().ok()?;
        if KEYS.iter().any(|key| values[*key as usize] > key.maximum()) {
            return None;
        }
        Some(Self { mask, values })
    }
    fn overlay(self, mut inherited: Settings) -> Settings {
        for key in KEYS {
            if self.mask & (1 << key as u8) != 0 {
                inherited.set(key, self.values[key as usize]);
            }
        }
        inherited
    }
    fn merge(&mut self, baseline: Settings, draft: Settings, capabilities: Capabilities) {
        for key in KEYS {
            if capabilities.supports(key) && baseline.value(key) != draft.value(key) {
                self.mask |= 1 << key as u8;
                self.values[key as usize] = draft.value(key);
            }
        }
    }
}

/// A single versioned REG_BINARY keeps an Apply indivisible. An app-local mutex
/// serializes read/merge/write so another window's unrelated edits survive.
#[derive(Clone)]
pub struct Store {
    key: String,
}
impl Default for Store {
    fn default() -> Self {
        Self {
            key: OPTIONS_KEY.into(),
        }
    }
}
impl Store {
    /// Tests can only write below the app's separate OptionsTests namespace.
    pub fn isolated_for_test(id: &str) -> Result<Self> {
        if id.is_empty()
            || id.len() > 80
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        {
            return Err(Error::new(
                E_INVALID,
                "Invalid isolated settings identifier",
            ));
        }
        Ok(Self {
            key: format!("{TEST_PREFIX}{id}"),
        })
    }
    fn read(&self) -> Result<Overrides> {
        unsafe {
            let mut bytes = [0u8; 16 + COUNT];
            let mut length = bytes.len() as u32;
            let status = RegGetValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(&self.key),
                w!("State"),
                RRF_RT_REG_BINARY,
                None,
                Some(bytes.as_mut_ptr().cast()),
                Some(&mut length),
            );
            if status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND {
                return Ok(Overrides::default());
            }
            if status != ERROR_SUCCESS {
                return Err(Error::from_hresult(HRESULT::from_win32(status.0)));
            }
            Overrides::decode(&bytes[..length as usize]).ok_or_else(|| {
                Error::new(
                    E_INVALID,
                    "Invalid or newer RustExplorer options; saved values were left intact",
                )
            })
        }
    }
    fn write(&self, value: Overrides) -> Result<()> {
        unsafe {
            let mut key = HKEY::default();
            RegCreateKeyW(HKEY_CURRENT_USER, &HSTRING::from(&self.key), &mut key).ok()?;
            let status = RegSetValueExW(key, w!("State"), None, REG_BINARY, Some(&value.encode()));
            let _ = RegCloseKey(key);
            status.ok()
        }
    }
    pub fn load(&self) -> Result<Settings> {
        Ok(self.read()?.overlay(Settings::from_windows()))
    }
    pub fn commit(
        &self,
        baseline: Settings,
        draft: Settings,
        capabilities: Capabilities,
    ) -> Result<Settings> {
        let _lock = StoreLock::acquire()?;
        let mut saved = self.read()?;
        saved.merge(baseline, draft, capabilities);
        self.write(saved)?;
        Ok(saved.overlay(Settings::from_windows()))
    }
    #[cfg(test)]
    pub fn remove_isolated_test_data(&self) -> Result<()> {
        if !self.key.starts_with(TEST_PREFIX) {
            return Err(Error::new(
                E_ACCESSDENIED,
                "Only isolated test settings can be removed",
            ));
        }
        unsafe {
            let status = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(&self.key));
            if status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND {
                Ok(())
            } else {
                status.ok()
            }
        }
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(attributes: *const u8, initial: i32, name: *const u16) -> isize;
    fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
    fn ReleaseMutex(handle: isize) -> i32;
    fn CloseHandle(handle: isize) -> i32;
}
struct StoreLock(isize);
impl StoreLock {
    fn acquire() -> Result<Self> {
        unsafe {
            let handle = CreateMutexW(
                std::ptr::null(),
                0,
                w!("Local\\RustExplorer.Options").as_ptr(),
            );
            if handle == 0 {
                return Err(Error::from_win32());
            }
            match WaitForSingleObject(handle, 0) {
                0 | 0x80 => Ok(Self(handle)),
                _ => {
                    CloseHandle(handle);
                    Err(Error::new(
                        HRESULT::from_win32(ERROR_TIMEOUT.0),
                        "Another window is saving options; try Apply again",
                    ))
                }
            }
        }
    }
}
impl Drop for StoreLock {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

const TREE: i32 = 30120;
const EXPLANATION: i32 = 30200;
const GENERAL_DEFAULTS: i32 = 30107;
const VIEW_DEFAULTS: i32 = 30121;
const SEARCH_DEFAULTS: i32 = 30986;
const STARTUP: i32 = 30108;
const SAME_WINDOW: i32 = 30100;
const NEW_WINDOW: i32 = 30101;
const SINGLE_CLICK: i32 = 30102;
const DOUBLE_CLICK: i32 = 30103;
const UNDERLINE_ALWAYS: i32 = 30104;
const UNDERLINE_HOVER: i32 = 30105;
const SEARCH_SYSTEM: i32 = 30984;

#[derive(Clone, Copy)]
enum RowKind {
    Group,
    Check(Key, bool),
    Radio(Key, u8),
    Unavailable(bool, &'static str),
}
struct RowSpec {
    parent: Option<usize>,
    title: &'static str,
    kind: RowKind,
}
const NAV_REASON: &str = "Эта настройка области навигации пока недоступна в RustExplorer.";
const ROWS: &[RowSpec] = &[
    RowSpec { parent: None, title: "Область навигации", kind: RowKind::Group },
    RowSpec { parent: Some(0), title: "Всегда отображать состояние доступности", kind: RowKind::Unavailable(false, NAV_REASON) },
    RowSpec { parent: Some(0), title: "Отобразить все папки", kind: RowKind::Unavailable(false, NAV_REASON) },
    RowSpec { parent: Some(0), title: "Показать библиотеки", kind: RowKind::Unavailable(false, NAV_REASON) },
    RowSpec { parent: Some(0), title: "Показать сеть", kind: RowKind::Unavailable(true, NAV_REASON) },
    RowSpec { parent: Some(0), title: "Показать этот компьютер", kind: RowKind::Unavailable(true, NAV_REASON) },
    RowSpec { parent: Some(0), title: "Развернуть до открытой папки", kind: RowKind::Unavailable(false, NAV_REASON) },
    RowSpec { parent: None, title: "Файлы и папки", kind: RowKind::Group },
    RowSpec { parent: Some(7), title: "Восстанавливать прежние окна папок при входе в систему", kind: RowKind::Unavailable(false, "Восстановление сеанса и автозапуск не реализованы.") },
    RowSpec { parent: Some(7), title: "Всегда отображать значки, а не эскизы", kind: RowKind::Check(Key::IconsOnly, false) },
    RowSpec { parent: Some(7), title: "Выводить полный путь в заголовке окна", kind: RowKind::Check(Key::FullPathTitle, false) },
    RowSpec { parent: Some(7), title: "Запускать окна с папками в отдельном процессе", kind: RowKind::Unavailable(false, "RustExplorer уже работает отдельно от Explorer; этот системный параметр не изменяется.") },
    RowSpec { parent: Some(7), title: "Использовать мастер общего доступа (рекомендуется)", kind: RowKind::Unavailable(true, "Системный мастер общего доступа не управляется RustExplorer.") },
    RowSpec { parent: Some(7), title: "Использовать флажки для выбора элементов", kind: RowKind::Check(Key::ItemCheckboxes, false) },
    RowSpec { parent: Some(7), title: "Отображать буквы дисков", kind: RowKind::Unavailable(true, NAV_REASON) },
    RowSpec { parent: Some(7), title: "Отображать значки файлов на эскизах", kind: RowKind::Unavailable(true, "Наложение значка типа файла на эскиз пока недоступно.") },
    RowSpec { parent: Some(7), title: "Отображать обработчики просмотра в панели просмотра", kind: RowKind::Unavailable(true, "Произвольные Shell-обработчики предпросмотра не реализованы; встроенный просмотр работает отдельно.") },
    RowSpec { parent: Some(7), title: "Отображать описание для папок и элементов рабочего стола", kind: RowKind::Check(Key::InfoTips, false) },
    RowSpec { parent: Some(7), title: "Отображать сведения о размере файлов в подсказках папок", kind: RowKind::Unavailable(true, "Подсчёт содержимого папок для подсказок пока недоступен.") },
    RowSpec { parent: Some(7), title: "Отображать сжатые или зашифрованные файлы NTFS другим цветом", kind: RowKind::Check(Key::ColorFiles, false) },
    RowSpec { parent: Some(7), title: "Показать уведомления поставщика синхронизации", kind: RowKind::Unavailable(true, "Уведомления поставщиков синхронизации не реализованы.") },
    RowSpec { parent: Some(7), title: "Показывать строку состояния", kind: RowKind::Check(Key::StatusBar, false) },
    RowSpec { parent: Some(7), title: "При вводе текста в режиме «Список»", kind: RowKind::Group },
    RowSpec { parent: Some(22), title: "Автоматически вводить текст в поле поиска", kind: RowKind::Radio(Key::TypeAheadSearch, 1) },
    RowSpec { parent: Some(22), title: "Выделять введенный элемент в списке", kind: RowKind::Radio(Key::TypeAheadSearch, 0) },
    RowSpec { parent: Some(7), title: "Скрывать защищенные системные файлы (рекомендуется)", kind: RowKind::Check(Key::ShowProtected, true) },
    RowSpec { parent: Some(7), title: "Скрывать конфликты слияния папок", kind: RowKind::Unavailable(true, "Подтверждения слияния принадлежат Shell-операции; собственного переключателя нет.") },
    RowSpec { parent: Some(7), title: "Скрывать пустые диски", kind: RowKind::Unavailable(true, NAV_REASON) },
    RowSpec { parent: Some(7), title: "Скрывать расширения для зарегистрированных типов файлов", kind: RowKind::Check(Key::HideExtensions, false) },
    RowSpec { parent: Some(7), title: "Скрытые файлы и папки", kind: RowKind::Group },
    RowSpec { parent: Some(29), title: "Не показывать скрытые файлы, папки и диски", kind: RowKind::Radio(Key::ShowHidden, 0) },
    RowSpec { parent: Some(29), title: "Показывать скрытые файлы, папки и диски", kind: RowKind::Radio(Key::ShowHidden, 1) },
    RowSpec { parent: Some(7), title: "Уменьшить интервал между элементами (компактный вид)", kind: RowKind::Check(Key::Compact, false) },
];
impl RowKind {
    fn state(self, settings: Settings, capabilities: Capabilities) -> (bool, bool, bool) {
        match self {
            Self::Check(key, inverse) => (
                settings.enabled(key) != inverse,
                capabilities.supports(key),
                false,
            ),
            Self::Radio(key, value) => (
                settings.value(key) == value,
                capabilities.supports(key),
                true,
            ),
            Self::Unavailable(checked, _) => (checked, false, false),
            Self::Group => (false, false, false),
        }
    }
    fn explanation(self, capabilities: Capabilities) -> &'static str {
        match self {
            Self::Unavailable(_, reason) => reason,
            Self::Group => "Параметры действуют только в RustExplorer. Недоступные функции отключены.",
            Self::Check(key, _) | Self::Radio(key, _) if !capabilities.supports(key) =>
                "Эта настройка ещё не подключена к текущему представлению RustExplorer.",
            Self::Check(Key::ShowProtected, _) =>
                "Защищённые элементы имеют атрибуты «Скрытый» и «Системный». Для их показа также включите показ скрытых файлов.",
            Self::Check(Key::HideExtensions, _) =>
                "Меняется только подпись зарегистрированного типа. Реальное имя файла и путь сохраняются.",
            Self::Check(Key::Compact, _) =>
                "Уменьшается интервал в режимах «Таблица», «Список» и «Мелкие значки» папок и поиска RustExplorer.",
            Self::Check(Key::ItemCheckboxes, _) =>
                "Флажки выбирают элементы папок и поиска RustExplorer. Пробел переключает выбор; Shift выбирает диапазон.",
            Self::Check(Key::IconsOnly, _) =>
                "В папках, поиске, Главной и Галерее RustExplorer загружаются только значки. Панель предпросмотра работает отдельно.",
            _ => "Изменения вступят в силу после нажатия «Применить» или «ОК».",
        }
    }
}

// DIALOGEX templates use WORD storage and explicit DWORD alignment; no cast from
// an unaligned Vec<u8>. Bounds come from shell32 resource 29959/29960/29961.
struct Template {
    words: Vec<u16>,
    count: u16,
}
impl Template {
    fn new(width: i16, height: i16) -> Self {
        let mut result = Self {
            words: Vec::new(),
            count: 0,
        };
        result.words.extend([1, 0xffff]);
        result.dword(0);
        result.dword(WS_EX_CONTROLPARENT.0);
        result.dword(WS_CHILD.0 | WS_VISIBLE.0 | DS_CONTROL as u32 | DS_SETFONT as u32);
        result
            .words
            .extend([0, 0, 0, width as u16, height as u16, 0, 0, 0]);
        result.words.extend([8, 400, 0x0100]); // point size, weight, italic/charset
        result.string("MS Shell Dlg");
        result
    }
    fn dword(&mut self, value: u32) {
        self.words.extend([value as u16, (value >> 16) as u16]);
    }
    fn string(&mut self, value: &str) {
        self.words.extend(value.encode_utf16().chain([0]));
    }
    fn control(
        &mut self,
        class: &str,
        id: i32,
        text: &str,
        rect: [i16; 4],
        style: u32,
        extended: u32,
    ) {
        if self.words.len() % 2 != 0 {
            self.words.push(0);
        }
        self.dword(0);
        self.dword(extended);
        self.dword(WS_CHILD.0 | WS_VISIBLE.0 | style);
        self.words.extend(rect.map(|n| n as u16));
        self.dword(id as u32);
        self.string(class);
        self.string(text);
        self.words.push(0);
        self.count += 1;
        self.words[8] = self.count;
    }
    fn label(&mut self, text: &str, rect: [i16; 4]) {
        self.control("Static", -1, text, rect, 0, 0);
    }
    fn group(&mut self, text: &str, rect: [i16; 4]) {
        self.control("Button", -1, text, rect, BS_GROUPBOX as u32, 0);
    }
    fn button(&mut self, id: i32, text: &str, rect: [i16; 4], style: i32) {
        self.control("Button", id, text, rect, style as u32 | WS_TABSTOP.0, 0);
    }
    fn radio(&mut self, id: i32, text: &str, rect: [i16; 4], first: bool) {
        self.control(
            "Button",
            id,
            text,
            rect,
            BS_AUTORADIOBUTTON as u32 | if first { WS_GROUP.0 | WS_TABSTOP.0 } else { 0 },
            0,
        );
    }
    fn aligned(&self) -> Vec<u32> {
        self.words
            .chunks(2)
            .map(|pair| u32::from(pair[0]) | (u32::from(*pair.get(1).unwrap_or(&0)) << 16))
            .collect()
    }
}
fn templates() -> [Template; 3] {
    let mut general = Template::new(251, 226);
    general.label("Открыть RustExplorer для:", [7, 10, 92, 11]);
    general.control(
        "ComboBox",
        STARTUP,
        "",
        [105, 7, 135, 90],
        CBS_DROPDOWNLIST as u32 | WS_TABSTOP.0 | WS_VSCROLL.0,
        0,
    );
    general.group("Обзор папок", [7, 22, 233, 38]);
    general.radio(
        SAME_WINDOW,
        "Отк&рывать папки в одном и том же окне",
        [41, 32, 194, 10],
        true,
    );
    general.radio(
        NEW_WINDOW,
        "О&ткрывать каждую папку в отдельном окне",
        [41, 45, 194, 10],
        false,
    );
    general.group("Щелчки мышью", [7, 67, 233, 60]);
    general.radio(
        SINGLE_CLICK,
        "От&крывать одним щелчком, выделять указателем",
        [41, 79, 196, 10],
        true,
    );
    general.radio(
        DOUBLE_CLICK,
        "Откр&ывать двойным, а выделять одним щелчком",
        [41, 112, 196, 10],
        false,
    );
    general.radio(
        UNDERLINE_ALWAYS,
        "&Подчеркивать подписи значков",
        [54, 90, 178, 10],
        true,
    );
    general.radio(
        UNDERLINE_HOVER,
        "Подчеркивать подписи з&начков при наведении",
        [54, 101, 184, 10],
        false,
    );
    general.group("Конфиденциальность (недоступно)", [7, 134, 233, 71]);
    general.button(
        30084,
        "Показать недавно использованные файлы",
        [41, 144, 192, 10],
        BS_CHECKBOX,
    );
    general.button(
        30085,
        "Показать часто используемые папки",
        [41, 157, 192, 10],
        BS_CHECKBOX,
    );
    general.button(
        30089,
        "Показывать файлы из Office.com",
        [41, 170, 192, 10],
        BS_CHECKBOX,
    );
    general.label("История Главной ещё не подключена", [41, 187, 145, 10]);
    general.button(30086, "О&чистить", [190, 184, 42, 14], BS_PUSHBUTTON);
    general.button(
        GENERAL_DEFAULTS,
        "&Восстановить значения по умолчанию",
        [93, 208, 147, 14],
        BS_PUSHBUTTON,
    );
    let mut view = Template::new(240, 230);
    view.group("Представление папок", [10, 5, 220, 63]);
    view.label("Настройки ниже — для папок и поиска RustExplorer. Виртуальные папки используют настройки Windows.", [56, 15, 165, 28]);
    view.button(
        30123,
        "Применить к пап&кам",
        [56, 45, 84, 15],
        BS_PUSHBUTTON,
    );
    view.button(30122, "&Сброс вида папок", [147, 45, 75, 15], BS_PUSHBUTTON);
    view.label("Параметры файлов и поиска RustExplorer:", [10, 74, 220, 8]);
    view.control(
        "SysTreeView32",
        TREE,
        "Дополнительные параметры",
        [10, 84, 220, 120],
        WS_TABSTOP.0
            | WS_VSCROLL.0
            | TVS_HASBUTTONS
            | TVS_HASLINES
            | TVS_LINESATROOT
            | TVS_SHOWSELALWAYS
            | TVS_INFOTIP,
        WS_EX_CLIENTEDGE.0,
    );
    view.button(
        VIEW_DEFAULTS,
        "&Восстановить значения по умолчанию",
        [79, 211, 151, 14],
        BS_PUSHBUTTON,
    );
    let mut search = Template::new(240, 230);
    search.group("Как искать", [7, 7, 224, 37]);
    search.button(30983, "&Не использовать индекс при поиске системных файлов в папках (поиск может работать медленнее)", [20, 19, 200, 20], BS_CHECKBOX | BS_MULTILINE);
    search.group(
        "При поиске в неиндексированных расположениях",
        [7, 51, 224, 59],
    );
    search.button(
        SEARCH_SYSTEM,
        "Включать &системные папки",
        [20, 62, 200, 10],
        BS_CHECKBOX,
    );
    search.button(
        30985,
        "Включать с&жатые файлы (ZIP, CAB...)",
        [20, 73, 200, 10],
        BS_CHECKBOX,
    );
    search.button(
        30978,
        "Вс&егда искать по именам файлов и содержимому (может занять несколько минут)",
        [20, 84, 200, 20],
        BS_CHECKBOX | BS_MULTILINE,
    );
    search.button(
        SEARCH_DEFAULTS,
        "Восстановить значения по умолч&анию",
        [78, 115, 152, 14],
        BS_PUSHBUTTON,
    );
    search.label("RustExplorer ищет по именам файлов. Поиск внутри архивов и по содержимому недоступен. Системные настройки Windows не изменяются.", [10, 148, 220, 44]);
    // An accessible explanation is also exposed as the tree's per-item infotip.
    search.control(
        "Static",
        EXPLANATION,
        "Недоступные функции отключены.",
        [10, 202, 220, 20],
        0,
        0,
    );
    [general, view, search]
}

#[derive(Clone, Copy, Debug)]
#[allow(dead_code)] // Public modal result; the app applies through the callback.
pub struct Outcome {
    pub accepted: bool,
    pub settings: Settings,
    pub applies: usize,
}
struct Transaction {
    committed: Settings,
    draft: Settings,
    applies: usize,
}
impl Transaction {
    fn new(settings: Settings) -> Self {
        Self {
            committed: settings,
            draft: settings,
            applies: 0,
        }
    }
    fn dirty(&self) -> bool {
        self.draft != self.committed
    }
    fn cancel(&mut self) {
        self.draft = self.committed;
    }
    fn applied(&mut self, settings: Settings) -> (Settings, Effects) {
        let effects = Effects::between(self.committed, settings);
        self.committed = settings;
        self.draft = settings;
        self.applies += 1;
        (settings, effects)
    }
    #[cfg(test)]
    fn apply(
        &mut self,
        store: &Store,
        capabilities: Capabilities,
    ) -> Result<Option<(Settings, Effects)>> {
        if !self.dirty() {
            return Ok(None);
        }
        let settings = store.commit(self.committed, self.draft, capabilities)?;
        Ok(Some(self.applied(settings)))
    }
}
struct Dialog<'a> {
    transaction: RefCell<Transaction>,
    store: &'a Store,
    capabilities: Capabilities,
    callback: RefCell<&'a mut dyn FnMut(Settings, Effects)>,
    pages: [Cell<HWND>; 3],
    tree_items: RefCell<Vec<HTREEITEM>>,
    images: Cell<HIMAGELIST>,
    accepted: Cell<bool>,
    failed: Cell<bool>,
    applying: Cell<bool>,
}
struct PageContext<'a> {
    dialog: &'a Dialog<'a>,
    tab: usize,
}

/// Uses the OS property-sheet manager (native tabs, keyboard navigation and buttons).
/// `on_apply` runs after durable app persistence; it must update every live tab and
/// must not retain an App RefCell borrow across this modal call.
pub unsafe fn show(
    owner: HWND,
    store: &Store,
    capabilities: Capabilities,
    on_apply: &mut dyn FnMut(Settings, Effects),
) -> Result<Outcome> {
    let common = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_TREEVIEW_CLASSES | ICC_TAB_CLASSES | ICC_STANDARD_CLASSES,
    };
    if !InitCommonControlsEx(&common).as_bool() {
        return Err(Error::new(
            E_FAIL,
            "Could not initialize native Folder Options controls",
        ));
    }
    let dialog = Dialog {
        transaction: RefCell::new(Transaction::new(store.load()?)),
        store,
        capabilities,
        callback: RefCell::new(on_apply),
        pages: std::array::from_fn(|_| Cell::new(HWND::default())),
        tree_items: RefCell::new(Vec::new()),
        images: Cell::new(HIMAGELIST::default()),
        accepted: Cell::new(false),
        failed: Cell::new(false),
        applying: Cell::new(false),
    };
    let contexts: Vec<_> = (0..3)
        .map(|tab| PageContext {
            dialog: &dialog,
            tab,
        })
        .collect();
    let templates = templates();
    let mut resources: Vec<_> = templates.iter().map(Template::aligned).collect();
    let titles = [w!("Общие"), w!("Вид"), w!("Поиск")];
    let module = HINSTANCE(GetModuleHandleW(None)?.0);
    let mut pages: Vec<_> = (0..3)
        .map(|index| PROPSHEETPAGEW {
            dwSize: size_of::<PROPSHEETPAGEW>() as u32,
            dwFlags: PSP_DLGINDIRECT | PSP_USETITLE | PSP_PREMATURE,
            hInstance: module,
            Anonymous1: PROPSHEETPAGEW_0 {
                pResource: resources[index].as_mut_ptr().cast(),
            },
            pszTitle: titles[index],
            pfnDlgProc: Some(page_proc),
            lParam: LPARAM((&contexts[index] as *const PageContext) as isize),
            ..Default::default()
        })
        .collect();
    let mut header = PROPSHEETHEADERW_V2 {
        dwSize: size_of::<PROPSHEETHEADERW_V2>() as u32,
        dwFlags: PSH_PROPSHEETPAGE | PSH_NOCONTEXTHELP,
        hwndParent: owner,
        hInstance: module,
        pszCaption: w!("Параметры папок — RustExplorer"),
        nPages: pages.len() as u32,
        Anonymous3: PROPSHEETHEADERW_V2_2 {
            ppsp: pages.as_mut_ptr(),
        },
        ..Default::default()
    };
    let result = PropertySheetW(&mut header);
    #[cfg(test)]
    eprintln!(
        "PropertySheetW returned {result}, last_error={}, callback_failure={}",
        GetLastError().0,
        dialog.failed.get()
    );
    let images = dialog.images.replace(HIMAGELIST::default());
    if !images.is_invalid() {
        ImageList_Destroy(Some(images));
    }
    if result == -1 || dialog.failed.get() {
        return Err(Error::new(
            E_FAIL,
            "Could not complete the RustExplorer options dialog",
        ));
    }
    let state = dialog.transaction.borrow();
    Ok(Outcome {
        accepted: dialog.accepted.get(),
        settings: state.committed,
        applies: state.applies,
    })
}

unsafe extern "system" fn page_proc(h: HWND, message: u32, w: WPARAM, l: LPARAM) -> isize {
    // A callback must never unwind across user32's foreign stack.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        #[cfg(test)]
        if message == WM_APP + 44 {
            tests::UI_BARRIER.store(w.0, std::sync::atomic::Ordering::Release);
            return 1;
        }
        if message == WM_INITDIALOG {
            let page = &*(l.0 as *const PROPSHEETPAGEW);
            SetWindowLongPtrW(h, GWLP_USERDATA, page.lParam.0);
        }
        let pointer = GetWindowLongPtrW(h, GWLP_USERDATA) as *const PageContext;
        if pointer.is_null() {
            return 0;
        }
        let page = &*pointer;
        let dialog = page.dialog;
        if message == WM_INITDIALOG {
            dialog.pages[page.tab].set(h);
            dialog.initialize(h, page.tab);
            return 1;
        }
        if message == WM_COMMAND {
            return dialog.command(h, page.tab, (w.0 & 0xffff) as i32, (w.0 >> 16) as u32);
        }
        if message == WM_NOTIFY && l.0 != 0 {
            return dialog.notify(h, page.tab, l);
        }
        if page.tab == 1
            && [
                WM_DPICHANGED_AFTERPARENT,
                WM_THEMECHANGED,
                WM_SYSCOLORCHANGE,
            ]
            .contains(&message)
        {
            let tree = item(h, TREE);
            let images = make_state_images(tree);
            if !images.is_invalid() {
                self::message(
                    tree,
                    TVM_SETIMAGELIST,
                    TVSIL_STATE as usize,
                    images.0 as isize,
                );
                let old = dialog.images.replace(images);
                if !old.is_invalid() {
                    ImageList_Destroy(Some(old));
                }
            }
        }
        if message == WM_NCDESTROY {
            dialog.pages[page.tab].set(HWND::default());
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
        }
        0
    }))
    .unwrap_or_else(|_| {
        let pointer = GetWindowLongPtrW(h, GWLP_USERDATA) as *const PageContext;
        if !pointer.is_null() {
            (*pointer).dialog.failed.set(true);
        }
        SetWindowLongPtrW(
            h,
            WINDOW_LONG_PTR_INDEX(DWLP_MSGRESULT as i32),
            PSNRET_INVALID_NOCHANGEPAGE as isize,
        );
        1
    })
}

unsafe fn item(h: HWND, id: i32) -> HWND {
    GetDlgItem(Some(h), id).unwrap_or_default()
}
unsafe fn message(h: HWND, id: u32, w: usize, l: isize) -> LRESULT {
    SendMessageW(h, id, Some(WPARAM(w)), Some(LPARAM(l)))
}
unsafe fn enable(h: HWND, id: i32, enabled: bool) {
    let child = item(h, id);
    if !child.is_invalid() {
        EnableWindow(child, enabled);
    }
}
unsafe fn checked(h: HWND, id: i32, value: bool) {
    let _ = CheckDlgButton(h, id, if value { BST_CHECKED } else { BST_UNCHECKED });
}
unsafe fn dialog_result(h: HWND, value: u32) -> isize {
    SetWindowLongPtrW(
        h,
        WINDOW_LONG_PTR_INDEX(DWLP_MSGRESULT as i32),
        value as isize,
    );
    1
}

impl Dialog<'_> {
    unsafe fn initialize(&self, h: HWND, tab: usize) {
        if tab == 0 {
            for title in ["Главная", "Этот компьютер", "Загрузки"] {
                message(
                    item(h, STARTUP),
                    CB_ADDSTRING,
                    0,
                    HSTRING::from(title).as_ptr() as isize,
                );
            }
            for id in [30084, 30085, 30089, 30086] {
                enable(h, id, false);
            }
        } else if tab == 1 {
            enable(h, 30123, false);
            enable(h, 30122, false);
            self.initialize_tree(item(h, TREE));
        } else {
            // These readonly states describe this scanner, not promised future options.
            checked(h, 30983, true);
            checked(h, 30985, false);
            checked(h, 30978, false);
            for id in [30983, 30985, 30978] {
                enable(h, id, false);
            }
        }
        self.sync();
    }
    unsafe fn initialize_tree(&self, tree: HWND) {
        let images = make_state_images(tree);
        if images.is_invalid() {
            self.failed.set(true);
            return;
        }
        self.images.set(images);
        message(
            tree,
            TVM_SETIMAGELIST,
            TVSIL_STATE as usize,
            images.0 as isize,
        );
        let settings = self.transaction.borrow().draft;
        let mut items: Vec<HTREEITEM> = Vec::new();
        for (index, spec) in ROWS.iter().enumerate() {
            let text = HSTRING::from(spec.title);
            let mut insert = TVINSERTSTRUCTW {
                hParent: spec.parent.map_or(TVI_ROOT, |parent| items[parent]),
                hInsertAfter: TVI_LAST,
                Anonymous: TVINSERTSTRUCTW_0 {
                    item: TVITEMW {
                        mask: TVIF_TEXT | TVIF_PARAM | TVIF_STATE,
                        pszText: PWSTR(text.as_ptr() as *mut u16),
                        lParam: LPARAM(index as isize + 1),
                        stateMask: TREE_VIEW_ITEM_STATE_FLAGS(TVIS_STATEIMAGEMASK.0 | TVIS_BOLD.0),
                        state: if matches!(spec.kind, RowKind::Group) {
                            TVIS_BOLD
                        } else {
                            TREE_VIEW_ITEM_STATE_FLAGS(
                                state_image(spec.kind, settings, self.capabilities) << 12,
                            )
                        },
                        ..Default::default()
                    },
                },
            };
            let handle = HTREEITEM(
                message(
                    tree,
                    TVM_INSERTITEMW,
                    0,
                    (&mut insert as *mut TVINSERTSTRUCTW) as isize,
                )
                .0,
            );
            if handle.0 == 0 {
                self.failed.set(true);
                return;
            }
            items.push(handle);
        }
        *self.tree_items.borrow_mut() = items.clone();
        for (index, spec) in ROWS.iter().enumerate() {
            if matches!(spec.kind, RowKind::Group) {
                message(tree, TVM_EXPAND, TVE_EXPAND.0 as usize, items[index].0);
            }
        }
        message(tree, TVM_SELECTITEM, TVGN_CARET as usize, items[0].0);
        message(tree, TVM_SELECTITEM, TVGN_FIRSTVISIBLE as usize, items[0].0);
    }
    unsafe fn sync(&self) {
        let state = self.transaction.borrow();
        let settings = state.draft;
        let dirty = state.dirty();
        drop(state);
        let h = self.pages[0].get();
        if !h.is_invalid() {
            message(
                item(h, STARTUP),
                CB_SETCURSEL,
                settings.value(Key::Startup) as usize,
                0,
            );
            enable(h, STARTUP, self.capabilities.supports(Key::Startup));
            for (id, key, value) in [
                (SAME_WINDOW, Key::NewWindow, 0),
                (NEW_WINDOW, Key::NewWindow, 1),
                (SINGLE_CLICK, Key::SingleClick, 1),
                (DOUBLE_CLICK, Key::SingleClick, 0),
                (UNDERLINE_ALWAYS, Key::UnderlineHover, 0),
                (UNDERLINE_HOVER, Key::UnderlineHover, 1),
            ] {
                checked(h, id, settings.value(key) == value);
                let child = item(h, id);
                let style = GetWindowLongW(child, GWL_STYLE) as u32;
                SetWindowLongW(
                    child,
                    GWL_STYLE,
                    (if settings.value(key) == value {
                        style | WS_TABSTOP.0
                    } else {
                        style & !WS_TABSTOP.0
                    }) as i32,
                );
                enable(
                    h,
                    id,
                    self.capabilities.supports(key)
                        && (key != Key::UnderlineHover || settings.enabled(Key::SingleClick)),
                );
            }
            enable(
                h,
                GENERAL_DEFAULTS,
                KEYS.iter()
                    .any(|key| key.tab() == Tab::General && self.capabilities.supports(*key)),
            );
        }
        let h = self.pages[1].get();
        if !h.is_invalid() {
            let tree = item(h, TREE);
            let items = self.tree_items.borrow().clone();
            for (index, handle) in items.iter().enumerate() {
                if matches!(ROWS[index].kind, RowKind::Group) {
                    continue;
                }
                let mut item = TVITEMW {
                    mask: TVIF_STATE,
                    hItem: *handle,
                    stateMask: TVIS_STATEIMAGEMASK,
                    state: TREE_VIEW_ITEM_STATE_FLAGS(
                        state_image(ROWS[index].kind, settings, self.capabilities) << 12,
                    ),
                    ..Default::default()
                };
                message(tree, TVM_SETITEMW, 0, (&mut item as *mut TVITEMW) as isize);
            }
            enable(
                h,
                VIEW_DEFAULTS,
                KEYS.iter()
                    .any(|key| key.tab() == Tab::View && self.capabilities.supports(*key)),
            );
        }
        let h = self.pages[2].get();
        if !h.is_invalid() {
            checked(h, SEARCH_SYSTEM, settings.enabled(Key::SearchSystemFolders));
            enable(
                h,
                SEARCH_SYSTEM,
                self.capabilities.supports(Key::SearchSystemFolders),
            );
            enable(
                h,
                SEARCH_DEFAULTS,
                self.capabilities.supports(Key::SearchSystemFolders),
            );
        }
        for page in &self.pages {
            let h = page.get();
            if !h.is_invalid() {
                if let Ok(parent) = GetParent(h) {
                    message(
                        parent,
                        if dirty { PSM_CHANGED } else { PSM_UNCHANGED },
                        h.0 as usize,
                        0,
                    );
                }
            }
        }
    }
    unsafe fn command(&self, h: HWND, tab: usize, id: i32, code: u32) -> isize {
        if id == STARTUP && code == CBN_SELCHANGE {
            if self.capabilities.supports(Key::Startup) {
                let selected = message(item(h, STARTUP), CB_GETCURSEL, 0, 0).0;
                if (0..=2).contains(&selected) {
                    self.transaction
                        .borrow_mut()
                        .draft
                        .set(Key::Startup, selected as u8);
                    self.sync();
                }
            }
            return 1;
        }
        if code != BN_CLICKED {
            return 0;
        }
        if [GENERAL_DEFAULTS, VIEW_DEFAULTS, SEARCH_DEFAULTS].contains(&id) {
            self.transaction.borrow_mut().draft.restore(
                [Tab::General, Tab::View, Tab::Search][tab],
                self.capabilities,
            );
            self.sync();
            return 1;
        }
        let change = match id {
            SAME_WINDOW => Some((Key::NewWindow, 0)),
            NEW_WINDOW => Some((Key::NewWindow, 1)),
            SINGLE_CLICK => Some((Key::SingleClick, 1)),
            DOUBLE_CLICK => Some((Key::SingleClick, 0)),
            UNDERLINE_ALWAYS => Some((Key::UnderlineHover, 0)),
            UNDERLINE_HOVER => Some((Key::UnderlineHover, 1)),
            SEARCH_SYSTEM => Some((
                Key::SearchSystemFolders,
                u8::from(
                    !self
                        .transaction
                        .borrow()
                        .draft
                        .enabled(Key::SearchSystemFolders),
                ),
            )),
            _ => None,
        };
        if let Some((key, value)) = change {
            let current = self.transaction.borrow().draft;
            if self.capabilities.supports(key)
                && (key != Key::UnderlineHover || current.enabled(Key::SingleClick))
            {
                self.transaction.borrow_mut().draft.set(key, value);
                self.sync();
            }
            return 1;
        }
        0
    }
    unsafe fn toggle_row(&self, h: HWND, handle: HTREEITEM) {
        let index = self
            .tree_items
            .borrow()
            .iter()
            .position(|item| *item == handle);
        let Some(index) = index else { return };
        let kind = ROWS[index].kind;
        let current = self.transaction.borrow().draft;
        let (key, value) = match kind {
            RowKind::Check(key, _) => (key, u8::from(!current.enabled(key))),
            RowKind::Radio(key, value) => (key, value),
            _ => return,
        };
        if !self.capabilities.supports(key) || current.value(key) == value {
            return;
        }
        if key == Key::ShowProtected && value == 1 && MessageBoxW(
            Some(h), w!("Защищённые системные файлы нужны для работы Windows.\nПоказать их в RustExplorer?\n\nДля отображения также нужен показ скрытых файлов."),
            w!("Параметры папок"), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) != IDYES { return; }
        self.transaction.borrow_mut().draft.set(key, value);
        self.sync();
    }
    unsafe fn apply(&self, h: HWND, closing: bool) -> isize {
        if self.applying.replace(true) || self.failed.get() {
            return dialog_result(h, PSNRET_INVALID_NOCHANGEPAGE);
        }
        let (baseline, draft, dirty) = {
            let state = self.transaction.borrow();
            (state.committed, state.draft, state.dirty())
        };
        let result = if dirty {
            self.store
                .commit(baseline, draft, self.capabilities)
                .map(Some)
        } else {
            Ok(None)
        };
        match result {
            Ok(settings) => {
                if let Some(settings) = settings {
                    let (_, effects) = self.transaction.borrow_mut().applied(settings);
                    (self.callback.borrow_mut())(settings, effects);
                }
                if closing {
                    self.accepted.set(true);
                }
                self.sync();
                self.applying.set(false);
                dialog_result(h, PSNRET_NOERROR)
            }
            Err(error) => {
                MessageBoxW(
                    Some(h),
                    &HSTRING::from(format!(
                        "Не удалось сохранить параметры.\nИзменения не применены.\n\n{error}"
                    )),
                    w!("RustExplorer"),
                    MB_OK | MB_ICONERROR,
                );
                self.applying.set(false);
                dialog_result(h, PSNRET_INVALID_NOCHANGEPAGE)
            }
        }
    }
    unsafe fn notify(&self, h: HWND, _tab: usize, l: LPARAM) -> isize {
        let header = &*(l.0 as *const NMHDR);
        match header.code {
            PSN_APPLY => {
                let notification = &*(l.0 as *const PSHNOTIFY);
                return self.apply(h, notification.lParam.0 != 0);
            }
            PSN_RESET => {
                self.transaction.borrow_mut().cancel();
                self.accepted.set(false);
                return 0;
            }
            PSN_SETACTIVE => {
                self.sync();
                return dialog_result(h, 0);
            }
            _ => {}
        }
        if header.idFrom != TREE as usize {
            return 0;
        }
        match header.code {
            NM_CLICK => {
                let position = GetMessagePos();
                let mut point = POINT {
                    x: position as u16 as i16 as i32,
                    y: (position >> 16) as u16 as i16 as i32,
                };
                let tree = header.hwndFrom;
                ScreenToClient(tree, &mut point);
                let mut hit = TVHITTESTINFO {
                    pt: point,
                    ..Default::default()
                };
                message(
                    tree,
                    TVM_HITTEST,
                    0,
                    (&mut hit as *mut TVHITTESTINFO) as isize,
                );
                if hit.flags.0 & (TVHT_ONITEMSTATEICON.0 | TVHT_ONITEMLABEL.0 | TVHT_ONITEMICON.0)
                    != 0
                {
                    message(tree, TVM_SELECTITEM, TVGN_CARET as usize, hit.hItem.0);
                    self.toggle_row(h, hit.hItem);
                }
                0
            }
            TVN_KEYDOWN => {
                let key = &*(l.0 as *const NMTVKEYDOWN);
                if key.wVKey == VK_SPACE.0 {
                    let selected = HTREEITEM(
                        message(header.hwndFrom, TVM_GETNEXTITEM, TVGN_CARET as usize, 0).0,
                    );
                    self.toggle_row(h, selected);
                    return 1;
                }
                0
            }
            TVN_GETINFOTIPW => {
                let tip = &mut *(l.0 as *mut NMTVGETINFOTIPW);
                if tip.lParam.0 > 0
                    && tip.lParam.0 as usize <= ROWS.len()
                    && tip.cchTextMax > 0
                    && !tip.pszText.is_null()
                {
                    let explanation = ROWS[tip.lParam.0 as usize - 1]
                        .kind
                        .explanation(self.capabilities);
                    let mut units: Vec<_> = explanation
                        .encode_utf16()
                        .take(tip.cchTextMax as usize - 1)
                        .collect();
                    units.push(0);
                    std::ptr::copy_nonoverlapping(units.as_ptr(), tip.pszText.0, units.len());
                }
                0
            }
            NM_CUSTOMDRAW => {
                let draw = &mut *(l.0 as *mut NMTVCUSTOMDRAW);
                if draw.nmcd.dwDrawStage == CDDS_PREPAINT {
                    return dialog_result(h, CDRF_NOTIFYITEMDRAW);
                }
                if draw.nmcd.dwDrawStage == CDDS_ITEMPREPAINT && draw.nmcd.lItemlParam.0 > 0 {
                    if let Some(spec) = ROWS.get(draw.nmcd.lItemlParam.0 as usize - 1) {
                        if !matches!(spec.kind, RowKind::Group)
                            && !spec
                                .kind
                                .state(self.transaction.borrow().draft, self.capabilities)
                                .1
                        {
                            draw.clrText = COLORREF(GetSysColor(COLOR_GRAYTEXT));
                        }
                    }
                }
                dialog_result(h, CDRF_DODEFAULT)
            }
            _ => 0,
        }
    }
}

fn state_image(kind: RowKind, settings: Settings, capabilities: Capabilities) -> u32 {
    let (selected, enabled, radio) = kind.state(settings, capabilities);
    1 + u32::from(selected) + 2 * u32::from(!enabled) + 4 * u32::from(radio)
}
unsafe fn make_state_images(owner: HWND) -> HIMAGELIST {
    let edge = (16 * GetDpiForWindow(owner).max(96) / 96) as i32;
    // DrawFrameControl writes RGB but no alpha. A 24-bit masked list avoids the
    // solid black glyphs produced when that bitmap is interpreted as ARGB.
    let list = ImageList_Create(edge, edge, ILC_COLOR24 | ILC_MASK, 9, 0);
    if list.is_invalid() {
        return list;
    }
    let screen = GetDC(Some(owner));
    let dc = CreateCompatibleDC(Some(screen));
    let bitmap = CreateCompatibleBitmap(screen, edge, edge);
    if dc.is_invalid() || bitmap.is_invalid() {
        if !bitmap.is_invalid() {
            DeleteObject(bitmap.into());
        }
        if !dc.is_invalid() {
            DeleteDC(dc);
        }
        ReleaseDC(Some(owner), screen);
        ImageList_Destroy(Some(list));
        return HIMAGELIST::default();
    }
    let old = SelectObject(dc, bitmap.into());
    let brush = CreateSolidBrush(COLORREF(0xff00ff));
    let full = RECT {
        left: 0,
        top: 0,
        right: edge,
        bottom: edge,
    };
    // State index zero means no image; reserve its imagelist slot as well.
    FillRect(dc, &full, brush);
    ImageList_AddMasked(list, bitmap, COLORREF(0xff00ff));
    let theme = OpenThemeData(Some(owner), w!("Button"));
    for index in 0..8 {
        FillRect(dc, &full, brush);
        let mut rect = RECT {
            left: 1,
            top: 1,
            right: edge - 1,
            bottom: edge - 1,
        };
        let state = if index & 1 != 0 { DFCS_CHECKED.0 } else { 0 }
            | if index & 2 != 0 { DFCS_INACTIVE.0 } else { 0 }
            | if index & 4 != 0 {
                DFCS_BUTTONRADIO.0
            } else {
                DFCS_BUTTONCHECK.0
            };
        let themed = !theme.is_invalid()
            && DrawThemeBackground(
                theme,
                dc,
                if index & 4 != 0 {
                    BP_RADIOBUTTON.0
                } else {
                    BP_CHECKBOX.0
                },
                if index & 1 != 0 {
                    if index & 2 != 0 {
                        8
                    } else {
                        5
                    }
                } else if index & 2 != 0 {
                    4
                } else {
                    1
                },
                &rect,
                None,
            )
            .is_ok();
        if !themed {
            DrawFrameControl(dc, &mut rect, DFC_BUTTON, DFCS_STATE(state));
        }
        if ImageList_AddMasked(list, bitmap, COLORREF(0xff00ff)) < 0 {
            if !theme.is_invalid() {
                let _ = CloseThemeData(theme);
            }
            SelectObject(dc, old);
            DeleteObject(brush.into());
            DeleteObject(bitmap.into());
            DeleteDC(dc);
            ReleaseDC(Some(owner), screen);
            ImageList_Destroy(Some(list));
            return HIMAGELIST::default();
        }
    }
    if !theme.is_invalid() {
        let _ = CloseThemeData(theme);
    }
    SelectObject(dc, old);
    DeleteObject(brush.into());
    DeleteObject(bitmap.into());
    DeleteDC(dc);
    ReleaseDC(Some(owner), screen);
    list
}

/// Paint only visible item checkboxes. The host supplies hit targets, toggles only
/// that item's selection, and excludes these clicks from open/drag handling.
#[allow(dead_code)] // ItemCheckboxes remains gated until layout/input/UIA integration.
pub unsafe fn paint_item_checkbox(owner: HWND, dc: HDC, mut rect: RECT, selected: bool, hot: bool) {
    let theme = OpenThemeData(Some(owner), w!("Button"));
    if !theme.is_invalid() {
        let state = if selected {
            if hot {
                6
            } else {
                5
            }
        } else if hot {
            2
        } else {
            1
        };
        let result = DrawThemeBackground(theme, dc, BP_CHECKBOX.0, state, &rect, None);
        let _ = CloseThemeData(theme);
        if result.is_ok() {
            return;
        }
    }
    let state = DFCS_BUTTONCHECK.0
        | if selected { DFCS_CHECKED.0 } else { 0 }
        | if hot { DFCS_HOT.0 } else { 0 };
    DrawFrameControl(dc, &mut rect, DFC_BUTTON, DFCS_STATE(state));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    pub(super) static UI_BARRIER: AtomicUsize = AtomicUsize::new(0);

    struct Isolated(Store);
    impl Isolated {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            Self(
                Store::isolated_for_test(&format!(
                    "options-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ))
                .unwrap(),
            )
        }
    }
    impl Drop for Isolated {
        fn drop(&mut self) {
            self.0.remove_isolated_test_data().unwrap();
        }
    }
    fn capabilities() -> Capabilities {
        Capabilities::default().with(&KEYS)
    }

    #[test]
    fn protected_items_require_both_visibility_switches() {
        for show_hidden in [false, true] {
            for show_protected in [false, true] {
                let mut settings = Settings::default();
                settings.set(Key::ShowHidden, u8::from(show_hidden));
                settings.set(Key::ShowProtected, u8::from(show_protected));
                assert!(settings.accepts(0));
                assert!(settings.accepts(0x4)); // system-only is visible
                assert_eq!(settings.accepts(0x2), show_hidden);
                assert_eq!(settings.accepts(0x6), show_hidden && show_protected);
                assert_eq!(settings.accepts(0x16), show_hidden && show_protected);
                // directory too
            }
        }
    }
    #[test]
    fn extension_labels_preserve_unknown_types_folders_and_original_names() {
        let settings = Settings::default();
        let known = ExtensionRule {
            registered: true,
            ..Default::default()
        };
        for (name, expected) in [
            ("report.txt", "report"),
            ("backup.tar.gz", "backup.tar"),
            ("Пример.İ", "Пример"),
            (".gitignore", ".gitignore"),
            ("file.", "file."),
            ("README", "README"),
        ] {
            assert_eq!(settings.display_name(name, false, known), expected);
            assert_eq!(settings.display_name(name, true, known), name);
            assert_eq!(
                settings.display_name(name, false, ExtensionRule::default()),
                name
            );
        }
        let name = String::from("original.txt");
        assert_eq!(settings.display_name(&name, false, known), "original");
        assert_eq!(name, "original.txt");
        let mut show = settings;
        show.set(Key::HideExtensions, 0);
        assert_eq!(
            show.display_name(
                "link.lnk",
                false,
                ExtensionRule {
                    registered: true,
                    never_show: true,
                    always_show: false
                }
            ),
            "link"
        );
        assert_eq!(
            settings.display_name(
                "code.exe",
                false,
                ExtensionRule {
                    registered: true,
                    never_show: false,
                    always_show: true
                }
            ),
            "code.exe"
        );
    }
    #[test]
    fn search_does_not_bypass_hidden_rules_or_restrict_system_files() {
        let mut settings = Settings::default();
        settings.set(Key::SearchSystemFolders, 0);
        assert!(settings.search_descends(0x10));
        assert!(!settings.search_descends(0x14));
        settings.set(Key::SearchSystemFolders, 1);
        assert!(settings.search_descends(0x14));
        assert!(!settings.search_descends(0x16));
        settings.set(Key::ShowHidden, 1);
        assert!(!settings.search_descends(0x16));
        settings.set(Key::ShowProtected, 1);
        assert!(settings.search_descends(0x16));
    }
    #[test]
    fn malformed_or_future_state_is_rejected_before_any_partial_decode() {
        let mut saved = Overrides::default();
        saved.mask = 1 << Key::Startup as u8;
        saved.values[Key::Startup as usize] = 2;
        let valid = saved.encode();
        assert_eq!(
            Overrides::decode(&valid)
                .unwrap()
                .overlay(Settings::default())
                .startup_path(),
            "shell:Downloads"
        );
        for length in 0..valid.len() {
            assert!(Overrides::decode(&valid[..length]).is_none());
        }
        let mut wrong = valid.clone();
        wrong[7] = b'2';
        assert!(Overrides::decode(&wrong).is_none());
        let mut wrong = valid.clone();
        wrong[15] = 128;
        assert!(Overrides::decode(&wrong).is_none());
        let mut wrong = valid.clone();
        wrong[16] = 3;
        assert!(Overrides::decode(&wrong).is_none());
        let mut wrong = valid.clone();
        wrong[17] = 2;
        assert!(Overrides::decode(&wrong).is_none());
        let mut wrong = valid;
        wrong.push(0);
        assert!(Overrides::decode(&wrong).is_none());
    }
    #[test]
    fn startup_locations_cover_home_this_pc_and_downloads() {
        let mut settings = Settings::default();
        assert_eq!(
            settings.startup_path(),
            "::{F874310E-B6B7-47DC-BC84-B9E6B38F5903}"
        );
        settings.set(Key::Startup, 1);
        assert_eq!(
            settings.startup_path(),
            "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"
        );
        settings.set(Key::Startup, 2);
        assert_eq!(settings.startup_path(), "shell:Downloads");
    }
    #[test]
    fn defaults_are_page_scoped_and_leave_unsupported_preferences_untouched() {
        let mut settings = Settings { values: [1; COUNT] };
        let caps = Capabilities::default().with(&[Key::Compact, Key::SingleClick, Key::Startup]);
        settings.restore(Tab::View, caps);
        assert_eq!(settings.value(Key::Compact), 0);
        assert_eq!(settings.value(Key::ShowProtected), 1);
        assert_eq!(settings.value(Key::SingleClick), 1);
        settings.restore(Tab::General, caps);
        assert_eq!(settings.value(Key::SingleClick), 0);
        assert_eq!(settings.value(Key::Startup), 0);
        assert_eq!(settings.value(Key::SearchSystemFolders), 1);
    }
    #[test]
    fn apply_cancel_and_reopen_use_only_isolated_app_storage() {
        let fixture = Isolated::new();
        let initial = fixture.0.load().unwrap();
        let mut state = Transaction::new(initial);
        state
            .draft
            .set(Key::Compact, u8::from(!initial.enabled(Key::Compact)));
        state.cancel();
        assert!(!state.dirty());
        assert_eq!(fixture.0.read().unwrap().mask, 0);
        state
            .draft
            .set(Key::Compact, u8::from(!initial.enabled(Key::Compact)));
        let applied = state.apply(&fixture.0, capabilities()).unwrap().unwrap();
        assert!(applied.1.layout);
        assert_eq!(state.applies, 1);
        assert!(state.apply(&fixture.0, capabilities()).unwrap().is_none());
        state.draft.set(
            Key::HideExtensions,
            u8::from(!initial.enabled(Key::HideExtensions)),
        );
        state.cancel();
        assert_eq!(state.draft, applied.0);
        assert_eq!(fixture.0.load().unwrap(), applied.0);
        assert_eq!(fixture.0.read().unwrap().mask, 1 << Key::Compact as u8);
    }
    #[test]
    fn another_window_keeps_unrelated_edits_and_same_key_uses_last_apply() {
        let fixture = Isolated::new();
        let baseline = fixture.0.load().unwrap();
        let mut first = baseline;
        first.set(Key::Compact, u8::from(!baseline.enabled(Key::Compact)));
        fixture.0.commit(baseline, first, capabilities()).unwrap();
        let mut second = baseline;
        second.set(
            Key::HideExtensions,
            u8::from(!baseline.enabled(Key::HideExtensions)),
        );
        let combined = fixture.0.commit(baseline, second, capabilities()).unwrap();
        assert_eq!(combined.value(Key::Compact), first.value(Key::Compact));
        assert_eq!(
            combined.value(Key::HideExtensions),
            second.value(Key::HideExtensions)
        );
        let mut third = baseline;
        third.set(Key::Compact, baseline.value(Key::Compact));
        third.set(
            Key::ShowHidden,
            u8::from(!baseline.enabled(Key::ShowHidden)),
        );
        fixture.0.commit(combined, third, capabilities()).unwrap();
        assert_eq!(
            fixture.0.load().unwrap().value(Key::Compact),
            baseline.value(Key::Compact)
        );
        assert_eq!(
            fixture.0.load().unwrap().value(Key::ShowHidden),
            third.value(Key::ShowHidden)
        );
    }
    #[test]
    fn capability_gates_are_enforced_by_storage_as_well_as_controls() {
        let fixture = Isolated::new();
        let baseline = fixture.0.load().unwrap();
        let mut edited = baseline;
        edited.set(Key::Compact, u8::from(!baseline.enabled(Key::Compact)));
        edited.set(
            Key::ShowProtected,
            u8::from(!baseline.enabled(Key::ShowProtected)),
        );
        let applied = fixture
            .0
            .commit(
                baseline,
                edited,
                Capabilities::default().with(&[Key::Compact]),
            )
            .unwrap();
        assert_eq!(
            applied.value(Key::ShowProtected),
            baseline.value(Key::ShowProtected)
        );
        assert_eq!(fixture.0.read().unwrap().mask, 1 << Key::Compact as u8);
        assert!(Store::isolated_for_test("..\\Explorer").is_err());
        assert!(Store::default().remove_isolated_test_data().is_err());
    }
    #[test]
    fn single_click_never_opens_checkbox_drag_or_modifier_gestures() {
        for single in [false, true] {
            let mut settings = Settings::default();
            settings.set(Key::SingleClick, u8::from(single));
            assert_eq!(settings.opens_on_click(1, false, false, false), single);
            assert_eq!(settings.opens_on_click(2, false, false, false), !single);
            assert!(!settings.opens_on_click(1, true, false, false));
            assert!(!settings.opens_on_click(1, false, true, false));
            assert!(!settings.opens_on_click(1, false, false, true));
        }
    }
    #[test]
    fn compact_and_checkboxes_have_bounded_dpi_scaled_geometry() {
        let mut settings = Settings::default();
        assert_eq!(settings.details_row_pitch_96(), 28);
        settings.set(Key::Compact, 1);
        assert_eq!(settings.details_row_pitch_96(), 21);
        let row = RECT {
            left: 10,
            top: 20,
            right: 200,
            bottom: 100,
        };
        assert!(settings.checkbox_rect(row, 1.).is_none());
        settings.set(Key::ItemCheckboxes, 1);
        let rect = settings.checkbox_rect(row, 1.5).unwrap();
        assert_eq!(
            (rect.left, rect.top, rect.right, rect.bottom),
            (16, 26, 40, 50)
        );
        assert!(settings.checkbox_rect(row, f32::NAN).is_none());
        assert!(settings
            .checkbox_rect(RECT { bottom: 25, ..row }, 1.)
            .is_none());
    }
    #[test]
    fn original_tree_and_template_contracts_are_complete() {
        assert_eq!(ROWS.len(), 33);
        for (index, row) in ROWS.iter().enumerate() {
            if let Some(parent) = row.parent {
                assert!(parent < index);
                assert!(matches!(ROWS[parent].kind, RowKind::Group));
            }
        }
        let pages = templates();
        assert_eq!((pages[0].words[11], pages[0].words[12]), (251, 226));
        assert_eq!((pages[1].words[11], pages[1].words[12]), (240, 230));
        assert_eq!((pages[2].words[11], pages[2].words[12]), (240, 230));
        for page in pages {
            assert_eq!(page.words[8], page.count);
            assert!(page.count > 0);
            let aligned = page.aligned();
            assert_eq!(aligned.as_ptr() as usize % 4, 0);
        }
    }
    #[test]
    fn failed_apply_keeps_draft_and_previous_committed_snapshot() {
        let fixture = Isolated::new();
        let baseline = fixture.0.load().unwrap();
        let mut state = Transaction::new(baseline);
        state
            .draft
            .set(Key::Compact, u8::from(!baseline.enabled(Key::Compact)));
        unsafe {
            let mut key = HKEY::default();
            RegCreateKeyW(HKEY_CURRENT_USER, &HSTRING::from(&fixture.0.key), &mut key)
                .ok()
                .unwrap();
            let invalid = b"future-format-preserve-this";
            RegSetValueExW(key, w!("State"), None, REG_BINARY, Some(invalid))
                .ok()
                .unwrap();
            RegCloseKey(key).ok().unwrap();
        }
        assert!(state.apply(&fixture.0, capabilities()).is_err());
        assert!(state.dirty());
        assert_eq!(state.committed, baseline);
        assert_eq!(state.applies, 0);
        assert!(fixture.0.read().is_err());
    }
    #[test]
    fn saving_never_waits_for_a_busy_options_writer() {
        let fixture = Isolated::new();
        let baseline = fixture.0.load().unwrap();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (finish_tx, finish_rx) = std::sync::mpsc::channel();
        let writer = std::thread::spawn(move || {
            let _lock = StoreLock::acquire().unwrap();
            ready_tx.send(()).unwrap();
            finish_rx.recv().unwrap();
        });
        ready_rx.recv().unwrap();
        let result = fixture.0.commit(baseline, baseline, capabilities());
        finish_tx.send(()).unwrap();
        writer.join().unwrap();
        assert!(result.is_err());
        assert_eq!(fixture.0.read().unwrap().mask, 0);
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetThreadDesktop(thread: u32) -> isize;
        fn GetUserObjectInformationW(
            handle: isize,
            index: i32,
            buffer: *mut u16,
            bytes: u32,
            needed: *mut u32,
        ) -> i32;
        fn PrintWindow(window: HWND, dc: HDC, flags: u32) -> windows::core::BOOL;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }
    fn hidden_desktop() -> bool {
        unsafe {
            let mut buffer = [0u16; 128];
            let mut needed = 0;
            if GetUserObjectInformationW(
                GetThreadDesktop(GetCurrentThreadId()),
                2,
                buffer.as_mut_ptr(),
                (buffer.len() * 2) as u32,
                &mut needed,
            ) == 0
            {
                return false;
            }
            String::from_utf16_lossy(
                &buffer[..buffer.iter().position(|v| *v == 0).unwrap_or(buffer.len())],
            )
            .starts_with("RustParity")
        }
    }
    unsafe extern "system" fn find_sheet(h: HWND, l: LPARAM) -> windows::core::BOOL {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid != std::process::id() {
            return true.into();
        }
        let mut title = [0u16; 128];
        let count = GetWindowTextW(h, &mut title);
        if String::from_utf16_lossy(&title[..count as usize]) == "Параметры папок — RustExplorer"
        {
            *(l.0 as *mut HWND) = h;
            return false.into();
        }
        true.into()
    }
    fn ui_expect(value: bool, context: &str) -> std::result::Result<(), String> {
        if value {
            Ok(())
        } else {
            Err(context.into())
        }
    }
    unsafe fn ui_page(sheet: HWND, tab: usize) -> HWND {
        message(sheet, PSM_SETCURSEL, tab, 0);
        HWND(message(sheet, PSM_INDEXTOHWND, tab, 0).0 as *mut _)
    }
    unsafe fn ui_click(page: HWND, id: i32) {
        message(page, WM_COMMAND, id as usize, item(page, id).0 as isize);
    }
    fn ui_wait(mut ready: impl FnMut() -> bool, context: &str) -> std::result::Result<(), String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !ready() {
            if std::time::Instant::now() >= deadline {
                return Err(context.into());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Ok(())
    }
    unsafe fn ui_key(page: HWND, id: i32, key: VIRTUAL_KEY) -> std::result::Result<(), String> {
        let control = item(page, id);
        message(page, WM_NEXTDLGCTL, control.0 as usize, 1);
        PostMessageW(Some(control), WM_KEYDOWN, WPARAM(key.0 as usize), LPARAM(1))
            .map_err(|e| e.to_string())?;
        PostMessageW(
            Some(control),
            WM_KEYUP,
            WPARAM(key.0 as usize),
            LPARAM(0xc0000001u32 as isize),
        )
        .map_err(|e| e.to_string())?;
        if key == VK_ESCAPE {
            return Ok(());
        }
        let next = UI_BARRIER.load(Ordering::Acquire) + 1;
        PostMessageW(Some(page), WM_APP + 44, WPARAM(next), LPARAM(0))
            .map_err(|e| e.to_string())?;
        ui_wait(
            || UI_BARRIER.load(Ordering::Acquire) == next,
            "Native key messages did not complete",
        )
    }
    unsafe extern "system" fn evidence_control(h: HWND, l: LPARAM) -> windows::core::BOOL {
        let records = &mut *(l.0 as *mut String);
        let mut name = [0u16; 1024];
        let mut class = [0u16; 128];
        let count = GetWindowTextW(h, &mut name);
        let class_count = GetClassNameW(h, &mut class);
        let mut bounds = RECT::default();
        let _ = GetWindowRect(h, &mut bounds);
        records.push_str(&format!(
            "{},\"{}\",\"{}\",{},{},{},{},{},{}\n",
            GetDlgCtrlID(h),
            String::from_utf16_lossy(&class[..class_count as usize]).replace('"', "\"\""),
            String::from_utf16_lossy(&name[..count as usize]).replace('"', "\"\""),
            bounds.left,
            bounds.top,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            IsWindowVisible(h).as_bool(),
            IsWindowEnabled(h).as_bool()
        ));
        true.into()
    }
    unsafe fn ui_evidence(sheet: HWND, label: &str) -> std::result::Result<(), String> {
        let Some(directory) = std::env::var_os("RE_OPTIONS_EVIDENCE") else {
            return Ok(());
        };
        RedrawWindow(
            Some(sheet),
            None,
            None,
            RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW | RDW_FRAME,
        );
        let directory = std::path::PathBuf::from(directory);
        std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        let mut records = String::from("Id,Class,Name,X,Y,Width,Height,Visible,Enabled\n");
        let _ = EnumChildWindows(
            Some(sheet),
            Some(evidence_control),
            LPARAM((&mut records as *mut String) as isize),
        );
        std::fs::write(directory.join(format!("{label}.csv")), records)
            .map_err(|e| e.to_string())?;
        let mut bounds = RECT::default();
        GetWindowRect(sheet, &mut bounds).map_err(|e| e.to_string())?;
        let (width, height) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
        ui_expect(
            width > 0 && height > 0 && width < 4096 && height < 4096,
            "Invalid native capture bounds",
        )?;
        let screen = GetDC(Some(sheet));
        let dc = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let old = SelectObject(dc, bitmap.into());
        let printed = PrintWindow(sheet, dc, 2).as_bool();
        SelectObject(dc, old);
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let copied = GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        DeleteObject(bitmap.into());
        DeleteDC(dc);
        ReleaseDC(Some(sheet), screen);
        ui_expect(printed && copied == height, "Native window capture failed")?;
        let mut bmp = b"BM".to_vec();
        bmp.extend((54 + pixels.len() as u32).to_le_bytes());
        bmp.extend([0u8; 4]);
        bmp.extend(54u32.to_le_bytes());
        bmp.extend(40u32.to_le_bytes());
        bmp.extend(width.to_le_bytes());
        bmp.extend(height.to_le_bytes());
        bmp.extend(1u16.to_le_bytes());
        bmp.extend(32u16.to_le_bytes());
        bmp.extend([0u8; 24]);
        bmp.extend(pixels);
        std::fs::write(directory.join(format!("{label}.bmp")), bmp).map_err(|e| e.to_string())
    }
    unsafe fn ui_tree_space(page: HWND, index: usize) -> std::result::Result<(), String> {
        let tree = item(page, TREE);
        let mut current = HTREEITEM(message(tree, TVM_GETNEXTITEM, TVGN_ROOT as usize, 0).0);
        for _ in 0..index {
            current =
                HTREEITEM(message(tree, TVM_GETNEXTITEM, TVGN_NEXTVISIBLE as usize, current.0).0);
        }
        ui_expect(current.0 != 0, "Tree item missing")?;
        message(tree, TVM_SELECTITEM, TVGN_CARET as usize, current.0);
        message(tree, TVM_ENSUREVISIBLE, 0, current.0);
        message(tree, WM_KEYDOWN, VK_SPACE.0 as usize, 0);
        message(tree, WM_KEYUP, VK_SPACE.0 as usize, 0);
        Ok(())
    }
    fn run_native_scenario(scenario: u8) {
        let fixture = Isolated::new();
        let caps = if scenario == 3 {
            Capabilities::default()
        } else {
            capabilities()
        };
        if scenario == 2 {
            let baseline = fixture.0.load().unwrap();
            let mut seed = baseline;
            for key in KEYS {
                seed.set(
                    key,
                    if key == Key::Startup {
                        2
                    } else {
                        1 - Settings::default().value(key)
                    },
                );
            }
            fixture.0.commit(baseline, seed, capabilities()).unwrap();
        }
        let before = fixture.0.load().unwrap();
        let callbacks = std::sync::Arc::new(AtomicUsize::new(0));
        let callback_reader = callbacks.clone();
        let store = fixture.0.clone();
        let driver = std::thread::spawn(move || unsafe {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
            let mut sheet = HWND::default();
            loop {
                let _ = EnumWindows(Some(find_sheet), LPARAM((&mut sheet as *mut HWND) as isize));
                if !sheet.is_invalid() && IsWindowVisible(sheet).as_bool() {
                    break;
                }
                if std::time::Instant::now() >= deadline {
                    return Err("Native property sheet did not open".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let exercise = std::panic::catch_unwind(|| -> std::result::Result<(), String> {
                ui_expect(
                    !IsWindowEnabled(item(sheet, 12321)).as_bool(),
                    "Apply must initially be disabled",
                )?;
                let general = ui_page(sheet, 0);
                ui_expect(!general.is_invalid(), "General page missing")?;
                let view = ui_page(sheet, 1);
                let search = ui_page(sheet, 2);
                ui_expect(
                    !view.is_invalid() && !search.is_invalid(),
                    "Three pages must exist",
                )?;
                ui_expect(
                    !IsWindowEnabled(item(view, 30123)).as_bool(),
                    "Unsupported folder-template action enabled",
                )?;
                ui_expect(
                    !IsWindowEnabled(item(search, 30985)).as_bool(),
                    "Unsupported archive search enabled",
                )?;
                if scenario == 1 {
                    for tab in 0..3 {
                        ui_page(sheet, tab);
                        ui_evidence(sheet, &format!("page-{tab}"))?;
                    }
                }
                if scenario == 4 {
                    ui_page(sheet, 0);
                    ui_click(general, DOUBLE_CLICK);
                    ui_key(general, DOUBLE_CLICK, VK_UP)?;
                    ui_wait(
                        || IsDlgButtonChecked(general, SINGLE_CLICK) == BST_CHECKED.0,
                        "Arrow key did not select single-click",
                    )?;
                    ui_expect(
                        IsWindowEnabled(item(general, UNDERLINE_HOVER)).as_bool(),
                        "Single-click did not enable underline choices",
                    )?;
                    ui_key(general, UNDERLINE_HOVER, VK_UP)?;
                    ui_wait(
                        || IsDlgButtonChecked(general, UNDERLINE_ALWAYS) == BST_CHECKED.0,
                        "Underline radio group did not handle arrow key",
                    )?;
                    ui_expect(
                        IsDlgButtonChecked(general, SINGLE_CLICK) == BST_CHECKED.0,
                        "Underline group changed opening mode",
                    )?;
                    ui_key(general, SAME_WINDOW, VK_DOWN)?;
                    ui_wait(
                        || IsDlgButtonChecked(general, NEW_WINDOW) == BST_CHECKED.0,
                        "Browse radio group did not handle arrow key",
                    )?;
                    ui_expect(
                        IsDlgButtonChecked(general, SAME_WINDOW) == BST_UNCHECKED.0
                            && IsDlgButtonChecked(general, SINGLE_CLICK) == BST_CHECKED.0
                            && IsDlgButtonChecked(general, DOUBLE_CLICK) == BST_UNCHECKED.0
                            && IsDlgButtonChecked(general, UNDERLINE_ALWAYS) == BST_CHECKED.0
                            && IsDlgButtonChecked(general, UNDERLINE_HOVER) == BST_UNCHECKED.0,
                        "Keyboard radio groups did not retain independent, exclusive choices",
                    )?;
                    ui_expect(
                        IsWindowEnabled(item(sheet, 12321)).as_bool(),
                        "Keyboard edits did not enable Apply",
                    )?;
                    ui_evidence(sheet, "keyboard-edited")?;
                    message(sheet, PSM_PRESSBUTTON, PSBTN_APPLYNOW as usize, 0);
                    let keyboard_saved = store.load().map_err(|e| e.to_string())?;
                    ui_expect(
                        keyboard_saved.enabled(Key::NewWindow)
                            && keyboard_saved.enabled(Key::SingleClick)
                            && !keyboard_saved.enabled(Key::UnderlineHover),
                        "Keyboard choices were not committed to the actual settings",
                    )?;
                    ui_key(sheet, IDCANCEL.0, VK_ESCAPE)?;
                } else if scenario == 3 {
                    ui_expect(
                        !IsWindowEnabled(item(general, STARTUP)).as_bool(),
                        "Startup has no capability",
                    )?;
                    ui_expect(
                        !IsWindowEnabled(item(search, SEARCH_SYSTEM)).as_bool(),
                        "Search has no capability",
                    )?;
                    ui_page(sheet, 1);
                    ui_tree_space(view, 32)?;
                    ui_click(general, SINGLE_CLICK);
                    ui_expect(
                        !IsWindowEnabled(item(sheet, 12321)).as_bool(),
                        "Unsupported synthetic commands changed draft",
                    )?;
                    message(sheet, PSM_PRESSBUTTON, PSBTN_CANCEL as usize, 0);
                } else if scenario == 2 {
                    ui_page(sheet, 1);
                    ui_click(view, VIEW_DEFAULTS);
                    message(sheet, PSM_PRESSBUTTON, PSBTN_APPLYNOW as usize, 0);
                    let saved = store.load().map_err(|e| e.to_string())?;
                    ui_expect(
                        !saved.enabled(Key::Compact) && !saved.enabled(Key::ShowHidden),
                        "View defaults did not apply",
                    )?;
                    ui_expect(
                        saved.enabled(Key::SingleClick) && !saved.enabled(Key::SearchSystemFolders),
                        "View defaults changed another tab",
                    )?;
                    ui_page(sheet, 0);
                    ui_click(general, GENERAL_DEFAULTS);
                    ui_expect(
                        IsDlgButtonChecked(general, DOUBLE_CLICK) == BST_CHECKED.0,
                        "General defaults did not select double-click",
                    )?;
                    ui_expect(
                        !IsWindowEnabled(item(general, UNDERLINE_HOVER)).as_bool(),
                        "Underline must disable with double-click",
                    )?;
                    ui_page(sheet, 2);
                    ui_click(search, SEARCH_DEFAULTS);
                    message(sheet, PSM_PRESSBUTTON, PSBTN_OK as usize, 0);
                } else {
                    ui_page(sheet, 1);
                    ui_tree_space(view, 32)?; // Compact mode, using native TreeView key handling.
                    ui_expect(
                        IsWindowEnabled(item(sheet, 12321)).as_bool(),
                        "Editing must enable Apply",
                    )?;
                    if scenario == 1 {
                        ui_evidence(sheet, "view-edited")?;
                        message(sheet, PSM_PRESSBUTTON, PSBTN_APPLYNOW as usize, 0);
                        ui_expect(
                            callback_reader.load(Ordering::Acquire) == 1,
                            "One Apply must invoke exactly one callback",
                        )?;
                        ui_expect(
                            !IsWindowEnabled(item(sheet, 12321)).as_bool(),
                            "Apply must disable after commit",
                        )?;
                        ui_expect(
                            store
                                .load()
                                .map_err(|e| e.to_string())?
                                .enabled(Key::Compact)
                                != before.enabled(Key::Compact),
                            "Applied density was not persisted",
                        )?;
                        ui_tree_space(view, 28)?; // Pending extension edit must be discarded on Cancel.
                    }
                    message(sheet, PSM_PRESSBUTTON, PSBTN_CANCEL as usize, 0);
                }
                Ok(())
            });
            let result = match exercise {
                Ok(value) => value,
                Err(_) => Err("Native test driver panicked".into()),
            };
            if result.is_err() {
                let _ = PostMessageW(Some(sheet), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            result
        });
        let observed = unsafe {
            show(HWND::default(), &fixture.0, caps, &mut |_, _| {
                callbacks.fetch_add(1, Ordering::AcqRel);
            })
        };
        let driven = driver.join().unwrap();
        eprintln!("scenario {scenario}: show={observed:?}, driver={driven:?}");
        driven.unwrap();
        let outcome = observed.unwrap();
        let saved = fixture.0.load().unwrap();
        match scenario {
            0 | 3 => {
                assert_eq!(outcome.applies, 0);
                assert!(!outcome.accepted);
                assert_eq!(saved, before);
                assert_eq!(fixture.0.read().unwrap().mask, 0);
            }
            1 => {
                assert_eq!(outcome.applies, 1);
                assert!(!outcome.accepted);
                assert_ne!(saved.enabled(Key::Compact), before.enabled(Key::Compact));
                assert_eq!(
                    saved.value(Key::HideExtensions),
                    before.value(Key::HideExtensions)
                );
            }
            2 => {
                assert!(outcome.accepted);
                assert_eq!(outcome.applies, 2);
                assert_eq!(saved, Settings::default());
            }
            4 => {
                assert_eq!(outcome.applies, 1);
                assert!(!outcome.accepted);
                assert!(saved.enabled(Key::NewWindow) && saved.enabled(Key::SingleClick));
                assert!(!saved.enabled(Key::UnderlineHover));
            }
            _ => unreachable!(),
        }
        assert_eq!(callbacks.load(Ordering::Acquire), outcome.applies);
        println!(
            "native scenario {scenario}: accepted={}, applies={}, persistence verified",
            outcome.accepted, outcome.applies
        );
    }
    #[test]
    #[ignore = "Requires tools/options-check.ps1 -Ui and a hidden RustParity desktop"]
    fn native_property_sheet() {
        assert!(
            hidden_desktop(),
            "Native UI checks must run on an isolated RustParity desktop"
        );
        for scenario in 0..5 {
            run_native_scenario(scenario);
        }
    }
}
