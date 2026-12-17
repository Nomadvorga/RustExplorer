//! Per-location view preferences owned by RustExplorer, independent of Shell bags.
use windows::{
    core::{w, HSTRING, PWSTR},
    Win32::{Foundation::ERROR_SUCCESS, System::Registry::*, UI::Shell::*},
};

const KEY: windows::core::PCWSTR = w!("Software\\RustExplorer\\FolderViews");
const COLUMN_KEY: windows::core::PCWSTR = w!("Software\\RustExplorer\\FolderColumns");
const MAX_VIEWS: usize = 1024;
const MAX_COLUMNS: usize = 14;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Setting {
    pub mode: i32,
    pub size: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Column {
    Name,
    Status,
    DateModified,
    Type,
    Size,
    Tags,
    TrackNumber,
    Title,
    Artists,
    Album,
    Length,
    DateCreated,
    Authors,
    Categories,
}

impl Column {
    pub const ALL: [Self; MAX_COLUMNS] = [
        Self::Name,
        Self::Status,
        Self::DateModified,
        Self::Type,
        Self::Size,
        Self::Tags,
        Self::TrackNumber,
        Self::Title,
        Self::Artists,
        Self::Album,
        Self::Length,
        Self::DateCreated,
        Self::Authors,
        Self::Categories,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Имя",
            Self::Status => "Состояние",
            Self::DateModified => "Дата изменения",
            Self::Type => "Тип",
            Self::Size => "Размер",
            Self::Tags => "Теги",
            Self::TrackNumber => "Номер дорожки",
            Self::Title => "Название",
            Self::Artists => "Исполнители",
            Self::Album => "Альбом",
            Self::Length => "Длина",
            Self::DateCreated => "Дата создания",
            Self::Authors => "Авторы",
            Self::Categories => "Категории",
        }
    }

    pub fn default_width(self) -> u16 {
        match self {
            Self::Name => 280,
            Self::Status => 110,
            Self::DateModified => 160,
            Self::Type => 130,
            Self::Size => 100,
            Self::Tags => 160,
            Self::TrackNumber => 90,
            Self::Title => 170,
            Self::Artists => 175,
            Self::Album => 160,
            Self::Length => 100,
            Self::DateCreated => 160,
            Self::Authors => 150,
            Self::Categories => 150,
        }
    }

    pub(crate) fn from_id(value: u8) -> Option<Self> {
        Self::ALL.get(value as usize).copied()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnSetting {
    pub column: Column,
    pub width: u16,
    pub visible: bool,
}

fn column(column: Column, width: u16) -> ColumnSetting {
    ColumnSetting {
        column,
        width,
        visible: true,
    }
}

pub fn default_columns(category: Option<&str>) -> Vec<ColumnSetting> {
    let columns = match category {
        Some("documents") => vec![
            column(Column::Name, 280),
            column(Column::Status, 110),
            column(Column::DateModified, 160),
            column(Column::Type, 130),
            column(Column::Size, 100),
        ],
        Some("pictures") => vec![
            column(Column::Name, 260),
            column(Column::DateModified, 150),
            column(Column::Type, 130),
            column(Column::Size, 100),
            column(Column::Tags, 160),
        ],
        Some("music") => vec![
            column(Column::Name, 200),
            column(Column::TrackNumber, 90),
            column(Column::Title, 170),
            column(Column::Artists, 175),
            column(Column::Album, 160),
        ],
        Some("videos") => vec![
            column(Column::Name, 260),
            column(Column::DateModified, 150),
            column(Column::Type, 125),
            column(Column::Size, 100),
            column(Column::Length, 100),
        ],
        _ => vec![
            column(Column::Name, 360),
            column(Column::DateModified, 170),
            column(Column::Type, 135),
            column(Column::Size, 120),
        ],
    };
    columns
}

fn valid_columns(columns: &[ColumnSetting]) -> bool {
    !columns.is_empty()
        && columns.len() <= MAX_COLUMNS
        && columns
            .iter()
            .any(|c| c.column == Column::Name && c.visible)
        && columns.iter().all(|c| (48..=1200).contains(&c.width))
        && columns
            .iter()
            .map(|c| c.column)
            .collect::<std::collections::HashSet<_>>()
            .len()
            == columns.len()
}

fn encode_columns(path: &str, columns: &[ColumnSetting]) -> Vec<u8> {
    let mut bytes = b"RECOL001".to_vec();
    bytes.extend((columns.len() as u16).to_le_bytes());
    for column in columns {
        bytes.push(column.column as u8);
        bytes.extend(column.width.to_le_bytes());
        bytes.push(column.visible as u8);
    }
    for unit in path.encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
    bytes
}

fn decode_columns(path: &str, bytes: &[u8]) -> Option<Vec<ColumnSetting>> {
    if bytes.len() < 10 || bytes.len() % 2 != 0 || &bytes[..8] != b"RECOL001" {
        return None;
    }
    let count = u16::from_le_bytes(bytes[8..10].try_into().ok()?) as usize;
    if count == 0 || count > MAX_COLUMNS {
        return None;
    }
    let text_at = 10 + count * 4;
    if text_at > bytes.len() {
        return None;
    }
    let stored = String::from_utf16(
        &bytes[text_at..]
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect::<Vec<_>>(),
    )
    .ok()?;
    if stored != path {
        return None;
    }
    let mut columns = Vec::with_capacity(count);
    for data in bytes[10..text_at].chunks_exact(4) {
        columns.push(ColumnSetting {
            column: Column::from_id(data[0])?,
            width: u16::from_le_bytes(data[1..3].try_into().ok()?),
            visible: match data[3] {
                0 => false,
                1 => true,
                _ => return None,
            },
        });
    }
    valid_columns(&columns).then_some(columns)
}

pub fn load_columns(path: &str) -> Vec<ColumnSetting> {
    let path = normalized(path);
    let name = HSTRING::from(value_name(&path));
    unsafe {
        let mut size = 0;
        if RegGetValueW(
            HKEY_CURRENT_USER,
            COLUMN_KEY,
            &name,
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut size),
        ) == ERROR_SUCCESS
            && (10..=65536).contains(&size)
        {
            let mut bytes = vec![0; size as usize];
            if RegGetValueW(
                HKEY_CURRENT_USER,
                COLUMN_KEY,
                &name,
                RRF_RT_REG_BINARY,
                None,
                Some(bytes.as_mut_ptr().cast()),
                Some(&mut size),
            ) == ERROR_SUCCESS
            {
                bytes.truncate(size as usize);
                if let Some(columns) = decode_columns(&path, &bytes) {
                    return columns;
                }
            }
        }
    }
    default_columns(crate::location::folder_category(&path))
}

pub fn save_columns(path: &str, columns: &[ColumnSetting]) {
    if path.is_empty() || path.len() > 30000 || !valid_columns(columns) {
        return;
    }
    let path = normalized(path);
    let name = HSTRING::from(value_name(&path));
    unsafe {
        let mut key = HKEY::default();
        if RegCreateKeyW(HKEY_CURRENT_USER, COLUMN_KEY, &mut key) == ERROR_SUCCESS {
            let _ = RegSetValueExW(
                key,
                &name,
                None,
                REG_BINARY,
                Some(&encode_columns(&path, columns)),
            );
            RegCloseKey(key);
        }
    }
}

// Measured with Explorer's IFolderView2 on Windows 11 build 26340. These are
// input bucket boundaries, not a list of interchangeable icon presets: e.g.
// the 48px preset belongs to the 47px bucket and zooms down to 44, not 47.
// Every integer size 16..=256 was checked in both directions. A wheel message
// advances one step regardless of its magnitude (including partial detents).
const ICON_ZOOM: &[(i32, i32, i32)] = &[
    (16, 18, 16),
    (18, 20, 17),
    (19, 20, 18),
    (20, 22, 19),
    (21, 23, 20),
    (23, 25, 22),
    (24, 26, 23),
    (25, 27, 23),
    (26, 28, 24),
    (27, 29, 25),
    (28, 30, 26),
    (29, 31, 27),
    (30, 32, 28),
    (31, 33, 29),
    (32, 34, 30),
    (33, 35, 31),
    (34, 37, 32),
    (35, 38, 33),
    (37, 39, 34),
    (38, 41, 35),
    (39, 42, 37),
    (41, 44, 38),
    (42, 45, 39),
    (44, 47, 41),
    (45, 49, 42),
    (47, 50, 44),
    (49, 52, 45),
    (50, 54, 47),
    (52, 56, 49),
    (54, 58, 50),
    (56, 60, 52),
    (58, 62, 54),
    (60, 64, 56),
    (62, 67, 58),
    (64, 69, 60),
    (67, 72, 62),
    (69, 74, 64),
    (72, 77, 67),
    (74, 80, 69),
    (77, 83, 72),
    (80, 86, 74),
    (83, 89, 77),
    (86, 92, 80),
    (89, 95, 83),
    (92, 99, 86),
    (95, 102, 89),
    (99, 106, 92),
    (102, 110, 95),
    (106, 114, 99),
    (110, 118, 102),
    (114, 122, 106),
    (118, 126, 110),
    (122, 131, 114),
    (126, 136, 118),
    (131, 140, 122),
    (136, 145, 126),
    (140, 151, 131),
    (145, 156, 136),
    (151, 162, 140),
    (156, 168, 145),
    (162, 174, 151),
    (168, 180, 156),
    (174, 186, 162),
    (180, 193, 168),
    (186, 200, 174),
    (193, 207, 180),
    (200, 215, 186),
    (207, 223, 193),
    (215, 231, 200),
    (223, 239, 207),
    (231, 248, 215),
    (239, 256, 223),
    (248, 256, 231),
    (256, 256, 239),
];

pub fn zoom(value: Setting, delta: i32) -> Setting {
    const LAYOUTS: [Setting; 4] = [
        Setting { mode: 8, size: 32 },
        Setting { mode: 6, size: 48 },
        Setting { mode: 4, size: 16 },
        Setting { mode: 3, size: 16 },
    ];
    let up = delta > 0;
    if let Some(index) = LAYOUTS.iter().position(|v| v.mode == value.mode) {
        return if up {
            LAYOUTS
                .get(index + 1)
                .copied()
                .unwrap_or(Setting { mode: 2, size: 16 })
        } else {
            LAYOUTS[index.saturating_sub(1)]
        };
    }
    let size = value.size.clamp(16, 256);
    if !up && size == 16 {
        return Setting { mode: 3, size: 16 };
    }
    let index = ICON_ZOOM.partition_point(|v| v.0 <= size).saturating_sub(1);
    let size = if up {
        ICON_ZOOM[index].1
    } else {
        ICON_ZOOM[index].2
    };
    Setting {
        mode: if size <= 32 { 2 } else { 1 },
        size,
    }
}

// UIA selection bounds measured independently of the cell pitch at 96 DPI.
// Interpolate imported non-preset sizes; all ordinary wheel stops and menu
// presets have their own measured entry. Text contributes to the height only.
pub fn icon_item_width(size: i32) -> i32 {
    const WIDTHS: &[(i32, i32)] = &[
        (33, 74),
        (62, 74),
        (67, 75),
        (72, 80),
        (77, 85),
        (83, 92),
        (89, 98),
        (95, 104),
        (96, 105),
        (102, 111),
        (110, 120),
        (118, 128),
        (126, 136),
        (136, 147),
        (145, 156),
        (156, 167),
        (168, 180),
        (180, 192),
        (193, 206),
        (207, 220),
        (223, 237),
        (239, 253),
        (256, 271),
    ];
    let index = WIDTHS.partition_point(|v| v.0 < size);
    if index == 0 {
        return WIDTHS[0].1;
    }
    if index == WIDTHS.len() {
        return WIDTHS[index - 1].1;
    }
    let (a, x) = WIDTHS[index - 1];
    let (b, y) = WIDTHS[index];
    x + ((size - a) * (y - x) + (b - a) / 2) / (b - a)
}

fn normalized(path: &str) -> String {
    let path = path.replace('/', "\\").to_lowercase();
    let trimmed = path.trim_end_matches('\\');
    if trimmed.ends_with(':') {
        format!("{trimmed}\\")
    } else {
        trimmed.into()
    }
}

fn value_name(path: &str) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in path.as_bytes() {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn valid(value: Setting) -> bool {
    ((1..=8).contains(&value.mode) && (8..=512).contains(&value.size))
        || (value.mode == -1 && (800..=3000).contains(&value.size))
}

fn encode(path: &str, value: Setting) -> Vec<u8> {
    let mut bytes = b"REVIEW01".to_vec();
    bytes.extend(value.mode.to_le_bytes());
    bytes.extend(value.size.to_le_bytes());
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    bytes.extend(time.to_le_bytes());
    for unit in path.encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
    bytes
}

fn decode(path: &str, bytes: &[u8]) -> Option<Setting> {
    if bytes.len() < 24 || bytes.len() % 2 != 0 || &bytes[..8] != b"REVIEW01" {
        return None;
    }
    let stored = String::from_utf16(
        &bytes[24..]
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect::<Vec<_>>(),
    )
    .ok()?;
    let value = Setting {
        mode: i32::from_le_bytes(bytes[8..12].try_into().ok()?),
        size: i32::from_le_bytes(bytes[12..16].try_into().ok()?),
    };
    (stored == path && valid(value)).then_some(value)
}

pub fn load(path: &str) -> Option<Setting> {
    let path = normalized(path);
    let name = HSTRING::from(value_name(&path));
    unsafe {
        let mut size = 0;
        if RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            &name,
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut size),
        ) != ERROR_SUCCESS
            || !(24..=65536).contains(&size)
        {
            return None;
        }
        let mut bytes = vec![0; size as usize];
        if RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            &name,
            RRF_RT_REG_BINARY,
            None,
            Some(bytes.as_mut_ptr().cast()),
            Some(&mut size),
        ) != ERROR_SUCCESS
        {
            return None;
        }
        bytes.truncate(size as usize);
        decode(&path, &bytes)
    }
}

pub fn save(path: &str, value: Setting) {
    if !valid(value) || path.is_empty() || path.len() > 30000 {
        return;
    }
    let path = normalized(path);
    let name = HSTRING::from(value_name(&path));
    unsafe {
        let mut key = HKEY::default();
        if RegCreateKeyW(HKEY_CURRENT_USER, KEY, &mut key) != ERROR_SUCCESS {
            return;
        }
        if RegSetValueExW(key, &name, None, REG_BINARY, Some(&encode(&path, value)))
            == ERROR_SUCCESS
        {
            // Bounded on-disk metadata, with no resident map or polling worker.
            let mut count = 0;
            RegQueryInfoKeyW(
                key,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(&mut count),
                None,
                None,
                None,
                None,
            );
            if count as usize > MAX_VIEWS {
                let mut entries = Vec::new();
                for index in 0..count {
                    let mut name = [0u16; 64];
                    let mut length = name.len() as u32;
                    if RegEnumValueW(
                        key,
                        index,
                        Some(PWSTR(name.as_mut_ptr())),
                        &mut length,
                        None,
                        None,
                        None,
                        None,
                    ) != ERROR_SUCCESS
                        || length >= name.len() as u32
                    {
                        continue;
                    }
                    let name = HSTRING::from_wide(&name[..length as usize]);
                    let mut size = 0;
                    if RegGetValueW(
                        key,
                        None,
                        &name,
                        RRF_RT_REG_BINARY,
                        None,
                        None,
                        Some(&mut size),
                    ) != ERROR_SUCCESS
                        || !(24..=65536).contains(&size)
                    {
                        continue;
                    }
                    let mut data = vec![0u8; size as usize];
                    if RegGetValueW(
                        key,
                        None,
                        &name,
                        RRF_RT_REG_BINARY,
                        None,
                        Some(data.as_mut_ptr().cast()),
                        Some(&mut size),
                    ) == ERROR_SUCCESS
                    {
                        let at = u64::from_le_bytes(data[16..24].try_into().unwrap());
                        entries.push((at, name));
                    }
                }
                entries.sort_by_key(|(at, _)| *at);
                for (_, name) in entries.into_iter().take(count as usize - MAX_VIEWS) {
                    RegDeleteValueW(key, &name);
                }
            }
        }
        RegCloseKey(key);
    }
}

#[derive(Default)]
pub struct Current {
    path: String,
    view: Option<IFolderView2>,
    observed: Option<Setting>,
    pub restored: bool,
}

impl Current {
    pub unsafe fn remember(&mut self) {
        let Some(view) = &self.view else { return };
        let (mut mode, mut size) = (FVM_AUTO, 0);
        if view.GetViewModeAndIconSize(&mut mode, &mut size).is_ok() {
            let actual = Setting { mode: mode.0, size };
            if self.observed.is_some_and(|old| old != actual) && valid(actual) {
                save(&self.path, actual);
                self.restored = true;
            }
            self.observed = Some(actual);
        }
    }

    pub unsafe fn sync(&mut self, path: &str, view: IFolderView2) {
        if self.path == path && self.view.is_some() {
            self.remember();
            return;
        }
        self.remember();
        *self = Self::default();
        // These views have their own layout; search result views are transient.
        if path.eq_ignore_ascii_case(crate::HOME)
            || path.eq_ignore_ascii_case(crate::gallery::PATH)
            || path.starts_with("search-ms:")
        {
            return;
        }
        if let Some(value) = load(path).filter(|v| v.mode != -1) {
            self.restored = view
                .SetViewModeAndIconSize(FOLDERVIEWMODE(value.mode), value.size)
                .is_ok();
        }
        self.path = path.into();
        self.view = Some(view);
        self.remember();
    }

    pub unsafe fn leaving(&mut self) {
        self.remember();
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_zoom_traverses_layouts_and_preserves_asymmetric_presets() {
        let layouts = [
            Setting { mode: 8, size: 32 },
            Setting { mode: 6, size: 48 },
            Setting { mode: 4, size: 16 },
            Setting { mode: 3, size: 16 },
            Setting { mode: 2, size: 16 },
        ];
        for pair in layouts.windows(2) {
            assert_eq!(zoom(pair[0], 120), pair[1]);
            assert_eq!(zoom(pair[1], -120), pair[0]);
        }
        assert_eq!(zoom(layouts[0], -120), layouts[0]);
        for (size, up, down) in [
            (17, 18, 16),
            (19, 20, 18),
            (32, 34, 30),
            (48, 50, 44),
            (96, 102, 89),
            (100, 106, 92),
            (104, 110, 95),
            (256, 256, 239),
        ] {
            for delta in [1, 60, 120, 240, 360] {
                assert_eq!(
                    zoom(
                        Setting {
                            mode: if size <= 32 { 2 } else { 1 },
                            size
                        },
                        delta
                    )
                    .size,
                    up
                );
                assert_eq!(
                    zoom(
                        Setting {
                            mode: if size <= 32 { 2 } else { 1 },
                            size
                        },
                        -delta
                    )
                    .size,
                    down
                );
            }
        }
        let mut value = Setting { mode: 2, size: 16 };
        for size in [
            18, 20, 22, 23, 25, 27, 29, 31, 33, 35, 38, 41, 44, 47, 50, 54, 58, 62, 67, 72, 77, 83,
            89, 95, 102, 110, 118, 126, 136, 145, 156, 168, 180, 193, 207, 223, 239, 256,
        ] {
            value = zoom(value, 120);
            assert_eq!(
                value,
                Setting {
                    mode: if size <= 32 { 2 } else { 1 },
                    size
                }
            );
        }
    }

    #[test]
    fn folder_preferences_are_case_insensitive_and_scope_specific() {
        assert_eq!(normalized("C:/Photos/"), normalized("c:\\PHOTOS"));
        assert_eq!(normalized("C:/"), "c:\\");
        assert_ne!(
            value_name(&normalized("C:/Photo")),
            value_name(&normalized("C:/Photos"))
        );
        let path = normalized("C:/Photos/Пример");
        let value = Setting { mode: 1, size: 156 };
        let bytes = encode(&path, value);
        assert_eq!(decode(&path, &bytes), Some(value));
        assert_eq!(decode(&normalized("C:/Other"), &bytes), None);
        assert_eq!(decode(&path, &bytes[..20]), None);
        assert_eq!(
            decode(
                &path,
                &encode(
                    &path,
                    Setting {
                        mode: 1,
                        size: -100
                    }
                )
            ),
            None
        );
    }

    #[test]
    fn detail_profiles_keep_order_visibility_and_path_scope() {
        let path = normalized("C:/Photos/Пример");
        let mut columns = default_columns(Some("pictures"));
        columns[1].visible = false;
        columns[0].width = 512;
        let bytes = encode_columns(&path, &columns);
        assert_eq!(decode_columns(&path, &bytes), Some(columns.clone()));
        assert_eq!(
            decode_columns(&normalized("C:/Photos/Другая"), &bytes),
            None
        );
        assert!(valid_columns(&columns));
        assert!(!valid_columns(&[ColumnSetting {
            column: Column::Name,
            width: 47,
            visible: true,
        }]));
        assert!(!valid_columns(&[
            ColumnSetting {
                column: Column::Name,
                width: 100,
                visible: true,
            },
            ColumnSetting {
                column: Column::Name,
                width: 100,
                visible: true,
            },
        ]));
    }

    #[test]
    fn category_defaults_match_explorer_folder_templates() {
        for (category, expected) in [
            (
                "documents",
                &[
                    Column::Name,
                    Column::Status,
                    Column::DateModified,
                    Column::Type,
                    Column::Size,
                ][..],
            ),
            (
                "pictures",
                &[
                    Column::Name,
                    Column::DateModified,
                    Column::Type,
                    Column::Size,
                    Column::Tags,
                ][..],
            ),
            (
                "music",
                &[
                    Column::Name,
                    Column::TrackNumber,
                    Column::Title,
                    Column::Artists,
                    Column::Album,
                ][..],
            ),
            (
                "videos",
                &[
                    Column::Name,
                    Column::DateModified,
                    Column::Type,
                    Column::Size,
                    Column::Length,
                ][..],
            ),
            (
                "downloads",
                &[
                    Column::Name,
                    Column::DateModified,
                    Column::Type,
                    Column::Size,
                ][..],
            ),
        ] {
            let actual: Vec<_> = default_columns(Some(category))
                .into_iter()
                .map(|column| column.column)
                .collect();
            assert_eq!(actual, expected);
        }
    }
}
