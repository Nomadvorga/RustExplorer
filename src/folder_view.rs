//! Per-location view preferences owned by RustExplorer, independent of Shell bags.
use windows::{
    core::{w, HSTRING, PWSTR},
    Win32::{Foundation::ERROR_SUCCESS, System::Registry::*, UI::Shell::*},
};

const KEY: windows::core::PCWSTR = w!("Software\\RustExplorer\\FolderViews");
const MAX_VIEWS: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Setting {
    pub mode: i32,
    pub size: i32,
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
}
