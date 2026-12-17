use std::path::Path;
use std::sync::LazyLock;
use windows::{
    core::HSTRING,
    Win32::{System::Com::CoTaskMemFree, UI::Shell::*},
};

pub(crate) fn item(path: &str) -> Option<IShellItem> {
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None).ok() }
}

pub(crate) fn display_name(path: &str) -> Option<String> {
    name(&item(path)?, SIGDN_NORMALDISPLAY)
}

pub(crate) fn name(item: &IShellItem, kind: SIGDN) -> Option<String> {
    unsafe {
        let ptr = item.GetDisplayName(kind).ok()?;
        let result = ptr.to_string().ok();
        CoTaskMemFree(Some(ptr.0.cast()));
        result.filter(|s| !s.is_empty())
    }
}

static KNOWN_FOLDER_PATHS: LazyLock<Vec<String>> = LazyLock::new(|| unsafe {
    [
        windows::core::GUID::from_u128(0x374de290_123f_4565_9164_39c4925e467b), // Downloads
        windows::core::GUID::from_u128(0xfdd39ad0_238f_46af_adb4_6c85480369c7), // Documents
        windows::core::GUID::from_u128(0x33e28130_4e1e_4676_835a_98395c3bc3bb), // Pictures
        windows::core::GUID::from_u128(0x4bd8d571_6d19_48d3_be97_422220080e43), // Music
        windows::core::GUID::from_u128(0x18989b1d_99b5_455b_841c_ab7c74e4dDFC), // Videos
    ]
    .into_iter()
    .filter_map(|id| {
        let path = SHGetKnownFolderPath(&id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let value = path.to_string().ok();
        CoTaskMemFree(Some(path.0.cast()));
        value
    })
    .collect()
});

/// True for the user's localized Documents, Downloads, Pictures, Music, or Videos root.
/// Their Shell display name stays concise even when full-path titles are enabled.
pub(crate) fn is_known_user_folder(path: &str) -> bool {
    let path = path.trim_end_matches(['\\', '/']);
    KNOWN_FOLDER_PATHS.iter().any(|known| {
        known
            .trim_end_matches(['\\', '/'])
            .eq_ignore_ascii_case(path)
    })
}

/// The physical folder profile used by Explorer's Details defaults. The
/// comparison is deliberately done against the resolved known-folder paths so
/// redirected OneDrive folders keep the same category as their Shell root.
pub(crate) fn folder_category(path: &str) -> Option<&'static str> {
    let path = path.trim_end_matches(['\\', '/']);
    for (category, root) in ["downloads", "documents", "pictures", "music", "videos"]
        .into_iter()
        .zip(KNOWN_FOLDER_PATHS.iter())
    {
        let root = root.trim_end_matches(['\\', '/']);
        if path.eq_ignore_ascii_case(root) || path.starts_with(&format!("{root}\\")) {
            return Some(category);
        }
    }
    None
}

fn expand(mut text: &str) -> String {
    let mut result = String::new();
    while let Some((before, rest)) = text.split_once('%') {
        let Some((key, after)) = rest.split_once('%') else {
            break;
        };
        result.push_str(before);
        if let Ok(value) = std::env::var(key) {
            result.push_str(&value);
            text = after;
        } else {
            result.push('%');
            text = rest;
        }
    }
    result.push_str(text);
    result
}

fn alias(text: &str) -> Option<&'static str> {
    match text.to_lowercase().as_str() {
        "this pc"
        | "my computer"
        | "computer"
        | "этот компьютер"
        | "мой компьютер"
        | "компьютер" => Some("MyComputerFolder"),
        "desktop" | "рабочий стол" => Some("Desktop"),
        "documents" | "документы" | "мои документы" => Some("Personal"),
        "downloads" | "загрузки" => Some("Downloads"),
        "pictures" | "изображения" => Some("My Pictures"),
        "music" | "музыка" => Some("My Music"),
        "videos" | "видео" => Some("My Video"),
        "network" | "сеть" => Some("NetworkPlacesFolder"),
        "recycle bin" | "корзина" => Some("RecycleBinFolder"),
        "control panel" | "панель управления" => Some("ControlPanelFolder"),
        "libraries" | "библиотеки" => Some("Libraries"),
        "home" | "главная" => Some(crate::HOME),
        "быстрый доступ" | "quick access" => {
            Some("::{679F85CB-0220-4080-B29B-5540CC05AAB6}")
        }
        "~" | "profile" | "профиль" => Some("Profile"),
        _ => None,
    }
}

pub fn resolve(input: &str, current: &str) -> Result<String, String> {
    let input = input.trim().trim_matches('"');
    if input.to_ascii_lowercase().starts_with("search-ms:") {
        return Ok(input.into());
    }
    let text = expand(input);
    if text.is_empty() || text.contains('\0') {
        return Err("Укажите путь к папке".into());
    }
    let mut path = text.replace('/', "\\");
    if path == "." {
        return Ok(current.into());
    }
    if path == ".." {
        return parent(current).ok_or_else(|| "Нет родительской папки".into());
    }
    if path.len() == 2 && path.ends_with(':') && path.as_bytes()[0].is_ascii_alphabetic() {
        path.push('\\');
    }
    let (head, tail) = path.split_once('\\').unwrap_or((&path, ""));
    let shell = head.to_ascii_lowercase().starts_with("shell:");
    let key = if shell { &head[6..] } else { head };
    if let Some(id) = alias(key) {
        let folder = format!("shell:{id}");
        path = if tail.is_empty() {
            folder
        } else {
            let base = item(&folder)
                .and_then(|i| name(&i, SIGDN_FILESYSPATH))
                .unwrap_or(folder);
            format!("{base}\\{tail}")
        };
    } else if !shell && !path.starts_with("::") && !Path::new(&path).is_absolute() {
        let base = if Path::new(current).is_absolute() {
            current.to_owned()
        } else {
            item(current)
                .and_then(|i| name(&i, SIGDN_FILESYSPATH))
                .ok_or_else(|| "Укажите полный путь".to_owned())?
        };
        path = Path::new(&base).join(path).to_string_lossy().into_owned();
    }
    if Path::new(&path).is_absolute() {
        path = std::path::absolute(&path)
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .into_owned();
        // The filesystem worker validates and enumerates this path. Creating a
        // Shell item here would put network/property-handler work on the UI.
        return Ok(path);
    }
    item(&path)
        .and_then(|i| name(&i, SIGDN_DESKTOPABSOLUTEPARSING))
        .ok_or_else(|| format!("Не удалось открыть «{input}»"))
}

fn encode(value: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            write!(out, "%{byte:02X}").unwrap();
        }
    }
    out
}

fn search_scope(uri: &str) -> Option<String> {
    let value = uri
        .split('&')
        .find_map(|p| p.strip_prefix("crumb=location:"))?;
    decode(value)
}
pub fn search_parts(uri: &str) -> Option<(String, String)> {
    let query = uri.strip_prefix("search-ms:query=")?.split('&').next()?;
    Some((decode(query)?, search_scope(uri)?))
}
fn decode(value: &str) -> Option<String> {
    let mut bytes = value.bytes();
    let mut decoded = Vec::new();
    while let Some(b) = bytes.next() {
        decoded.push(if b == b'%' {
            let high = (bytes.next()? as char).to_digit(16)?;
            let low = (bytes.next()? as char).to_digit(16)?;
            (high * 16 + low) as u8
        } else {
            b
        });
    }
    String::from_utf8(decoded)
        .ok()
        .filter(|s| !s.is_empty() && !s.contains('\0'))
}

pub fn search(query: &str, scope: &str) -> String {
    let mut uri = format!("search-ms:query={}", encode(query));
    let original;
    let scope = if scope.to_ascii_lowercase().starts_with("search-ms:") {
        original = search_scope(scope).unwrap_or_default();
        &original
    } else {
        scope
    };
    if !scope.is_empty() {
        uri.push_str("&crumb=location:");
        uri.push_str(&encode(scope));
    }
    uri
}

pub fn parent(path: &str) -> Option<String> {
    if path.to_ascii_lowercase().starts_with("search-ms:") {
        return search_scope(path);
    }
    // A top-level namespace item has the virtual desktop as its parent. Its
    // filesystem parsing name would take us back through the system drive.
    if path.starts_with("::{") && !path.contains('\\') {
        return None;
    }
    if path.to_ascii_lowercase().starts_with("shell:") {
        let canonical = name(&item(path)?, SIGDN_DESKTOPABSOLUTEPARSING)?;
        if !canonical.to_ascii_lowercase().starts_with("shell:") {
            return parent(&canonical);
        }
        return None;
    }
    if let Some(p) = Path::new(path).parent().filter(|p| p.is_absolute()) {
        return Some(p.to_string_lossy().into_owned());
    }
    if Path::new(path).is_absolute() {
        return Some(crate::PC.into());
    }
    let folder = unsafe { item(path)?.GetParent().ok()? };
    name(&folder, SIGDN_DESKTOPABSOLUTEPARSING).filter(|s| !s.eq_ignore_ascii_case(path))
}

pub unsafe fn subfolders(path: &str) -> Vec<(String, String)> {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::System::SystemServices::SFGAO_FOLDER;
    let settings = crate::preferences::snapshot();
    if crate::files::supports(path) {
        let mut entries = std::fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let metadata = entry.metadata().ok()?;
                (metadata.is_dir() && settings.accepts(metadata.file_attributes())).then(|| {
                    (
                        entry.file_name().to_string_lossy().into_owned(),
                        entry.path().to_string_lossy().into_owned(),
                    )
                })
            })
            .collect::<Vec<_>>();
        entries.sort_by(|a, b| StrCmpLogicalW(&HSTRING::from(&a.0), &HSTRING::from(&b.0)).cmp(&0));
        return entries;
    }
    let mut entries = Vec::new();
    let Some(items) = item(path).and_then(|i| {
        i.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems)
            .ok()
    }) else {
        return entries;
    };
    loop {
        let mut slot = [None];
        if items.Next(&mut slot, None).is_err() {
            break;
        }
        let Some(child) = slot[0].take() else { break };
        if !child
            .GetAttributes(SFGAO_FOLDER)
            .is_ok_and(|v| v.contains(SFGAO_FOLDER))
        {
            continue;
        }
        if let (Some(title), Some(target)) = (
            name(&child, SIGDN_NORMALDISPLAY),
            name(&child, SIGDN_FILESYSPATH).or_else(|| name(&child, SIGDN_DESKTOPABSOLUTEPARSING)),
        ) {
            if crate::files::supports(&target)
                && !std::fs::metadata(&target).is_ok_and(|m| settings.accepts(m.file_attributes()))
            {
                continue;
            }
            entries.push((title, target));
        }
    }
    entries.sort_by(|a, b| StrCmpLogicalW(&HSTRING::from(&a.0), &HSTRING::from(&b.0)).cmp(&0));
    entries
}

pub fn crumbs(path: &str, title: &str) -> Vec<(String, String)> {
    let mut result = Vec::new();
    let mut target = path.to_owned();
    loop {
        let physical = Path::new(&target).is_absolute();
        let label = if target.eq_ignore_ascii_case("::{679F85CB-0220-4080-B29B-5540CC05AAB6}") {
            "Быстрый доступ".into()
        } else if target.to_ascii_lowercase().starts_with("search-ms:") {
            "Результаты поиска".into()
        } else {
            item(&target)
                .and_then(|i| name(&i, SIGDN_NORMALDISPLAY))
                .filter(|s| !s.starts_with("::{"))
                .or_else(|| {
                    (!physical && result.is_empty() && !title.is_empty()).then(|| title.to_owned())
                })
                .unwrap_or_else(|| {
                    Path::new(&target)
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| target.clone())
                })
        };
        let next = parent(&target);
        result.push((label, target));
        let Some(p) = next else { break };
        if result.iter().any(|(_, v)| v.eq_ignore_ascii_case(&p)) {
            break;
        }
        target = p;
    }
    result.reverse();
    result
}
