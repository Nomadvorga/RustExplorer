use crate::{
    popup::{self, Row},
    sidebar::{small_icon, Icon},
};
use windows::{
    core::{w, Interface, Result, GUID, HSTRING, PCSTR, PCWSTR, PSTR, PWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

const FIRST: u32 = 1;
const LAST: u32 = 0x7fff;

struct Menu(HMENU);
impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

// A submenu tracked on its own gets position zero from USER32. Lazy Shell
// handlers may need its original position in the parent menu instead.
struct Handler {
    menu: HMENU,
    position: u32,
    v2: Option<IContextMenu2>,
    v3: Option<IContextMenu3>,
}

unsafe extern "system" fn forward(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    mut l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    if matches!(msg, WM_INITMENUPOPUP | WM_MENUCHAR)
        || (w.0 == 0 && matches!(msg, WM_DRAWITEM | WM_MEASUREITEM))
    {
        let handler = &*(data as *const Handler);
        if msg == WM_INITMENUPOPUP && w.0 == handler.menu.0 as usize {
            l = LPARAM(handler.position as isize);
        }
        if let Some(cm) = &handler.v3 {
            let mut result = LRESULT(0);
            if cm.HandleMenuMsg2(msg, w, l, Some(&mut result)).is_ok() {
                return result;
            }
        } else if let Some(cm) = &handler.v2 {
            if msg != WM_MENUCHAR && cm.HandleMenuMsg(msg, w, l).is_ok() {
                return LRESULT(1);
            }
        }
    }
    DefSubclassProc(hwnd, msg, w, l)
}

unsafe fn track(owner: HWND, p: POINT, cm: &IContextMenu, menu: HMENU, position: u32) -> u32 {
    let handler = Handler {
        menu,
        position,
        v2: cm.cast().ok(),
        v3: cm.cast().ok(),
    };
    let key = &handler as *const Handler as usize;
    if !SetWindowSubclass(owner, Some(forward), key, key).as_bool() {
        return 0;
    }
    let id = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        p.x,
        p.y,
        None,
        owner,
        None,
    )
    .0;
    let _ = RemoveWindowSubclass(owner, Some(forward), key);
    id as u32
}

unsafe fn verb(cm: &IContextMenu, id: u32) -> String {
    if !(FIRST..=LAST).contains(&id) {
        return String::new();
    }
    let mut buf = [0u16; 260];
    if cm
        .GetCommandString(
            (id - FIRST) as usize,
            GCS_VERBW,
            None,
            PSTR(buf.as_mut_ptr().cast()),
            buf.len() as u32,
        )
        .is_err()
    {
        return String::new();
    }
    String::from_utf16_lossy(buf.split(|&c| c == 0).next().unwrap_or_default()).to_lowercase()
}

fn row(id: &str, title: &str, icon: &str, hint: &str, submenu: bool) -> Row {
    Row {
        checked: false,
        id: id.into(),
        title: title.into(),
        icon: icon.into(),
        hint: hint.into(),
        submenu,
        image: Icon::default(),
        children: Vec::new(),
    }
}

unsafe fn shell_string(p: PWSTR) -> String {
    let value = p.to_string().unwrap_or_default();
    windows::Win32::System::Com::CoTaskMemFree(Some(p.0.cast()));
    value
}

unsafe fn resource_icon(reference: &str) -> Option<Icon> {
    let mut reference = reference.trim().trim_start_matches('@').to_owned();
    if reference.contains('%') {
        for (key, value) in std::env::vars_os() {
            reference = reference.replace(
                &format!("%{}%", key.to_string_lossy()),
                &value.to_string_lossy(),
            );
        }
    }
    let mut file: Vec<_> = reference.encode_utf16().chain([0]).collect();
    let index = PathParseIconLocationW(PWSTR(file.as_mut_ptr()));
    let mut icon = Icon::default();
    SHDefExtractIconW(PCWSTR(file.as_ptr()), index, 0, Some(&mut icon.0), None, 16)
        .ok()
        .ok()?;
    (!icon.0.is_invalid()).then_some(icon)
}

unsafe fn association_icon(ext: &str) -> Option<Icon> {
    let assoc = |kind| {
        let mut buf = [0u16; 2048];
        let mut n = buf.len() as u32;
        AssocQueryStringW(
            ASSOCF_NONE,
            kind,
            &HSTRING::from(ext),
            w!("open"),
            Some(PWSTR(buf.as_mut_ptr())),
            &mut n,
        )
        .ok()
        .ok()?;
        PCWSTR(buf.as_ptr())
            .to_string()
            .ok()
            .filter(|s| !s.is_empty())
    };
    if let Some(id) = assoc(ASSOCSTR_APPID).filter(|s| s.contains('!')) {
        let icon = small_icon(&format!("::{{4234d49b-0245-4df3-b780-3893943456e1}}\\{id}"));
        if !icon.0.is_invalid() {
            return Some(icon);
        }
    }
    assoc(ASSOCSTR_DEFAULTICON)
        .and_then(|s| resource_icon(&s))
        .or_else(|| assoc(ASSOCSTR_APPICONREFERENCE).and_then(|s| resource_icon(&s)))
        .or_else(|| assoc(ASSOCSTR_EXECUTABLE).and_then(|s| resource_icon(&s)))
}

unsafe fn command_icon(cmd: &IExplorerCommand, items: &IShellItemArray) -> Option<Icon> {
    resource_icon(&shell_string(cmd.GetIcon(items).ok()?))
}

unsafe fn rar_icon() -> Option<Icon> {
    registry_string(r"WinRAR\DefaultIcon", "")
        .and_then(|reference| resource_icon(&reference))
        .or_else(|| association_icon(".rar"))
}

unsafe fn registry_string(key: &str, value: &str) -> Option<String> {
    use windows::Win32::System::Registry::*;
    let mut buf = [0u16; 4096];
    let mut bytes = std::mem::size_of_val(&buf) as u32;
    RegGetValueW(
        HKEY_CLASSES_ROOT,
        &HSTRING::from(key),
        &HSTRING::from(value),
        RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
        None,
        Some(buf.as_mut_ptr().cast()),
        Some(&mut bytes),
    )
    .ok()
    .ok()?;
    PCWSTR(buf.as_ptr())
        .to_string()
        .ok()
        .filter(|s| !s.is_empty())
}

unsafe fn registry_keys(path: &str) -> Vec<String> {
    use windows::Win32::System::Registry::*;
    let mut key = HKEY::default();
    if RegOpenKeyExW(
        HKEY_CLASSES_ROOT,
        &HSTRING::from(path),
        None,
        KEY_READ,
        &mut key,
    )
    .is_err()
    {
        return Vec::new();
    }
    let mut result = Vec::new();
    for index in 0.. {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        if RegEnumKeyExW(
            key,
            index,
            Some(PWSTR(name.as_mut_ptr())),
            &mut len,
            None,
            None,
            None,
            None,
        )
        .is_err()
        {
            break;
        }
        result.push(String::from_utf16_lossy(&name[..len as usize]));
    }
    let _ = RegCloseKey(key);
    result
}

struct RegisteredCommand {
    item_type: String,
    verb: String,
    cls: GUID,
}

// Read the current user's installed declarations, not guessed product CLSIDs or
// executable command lines. Cache metadata only; COM objects stay on this STA.
unsafe fn registered_commands() -> &'static [RegisteredCommand] {
    static COMMANDS: std::sync::OnceLock<Vec<RegisteredCommand>> = std::sync::OnceLock::new();
    COMMANDS.get_or_init(|| {
        let mut commands = Vec::new();
        for item_type in ["Directory", "Folder", "AllFilesystemObjects", "*"] {
            let root = format!(r"{item_type}\shell");
            for verb in registry_keys(&root) {
                if let Some(cls) = registry_string(&format!(r"{root}\{verb}"), "ExplorerCommandHandler")
                    .and_then(|s| GUID::try_from(s.trim_matches(['{', '}'])).ok()) {
                    commands.push(RegisteredCommand { item_type: item_type.into(), verb, cls });
                }
            }
        }
        let repository = r"Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\PackageRepository\Packages";
        for package in registry_keys(r"PackagedCom\Package") {
            let Some(root) = registry_string(&format!(r"{repository}\{package}"), "Path") else {
                continue;
            };
            let Ok(xml) = std::fs::read_to_string(std::path::Path::new(&root).join("AppxManifest.xml")) else {
                continue;
            };
            let Ok(doc) = resvg::usvg::roxmltree::Document::parse(&xml) else { continue };
            for extension in doc.descendants().filter(|n| n.is_element()
                && n.tag_name().name() == "Extension"
                && n.attribute("Category") == Some("windows.fileExplorerContextMenus")) {
                for item in extension.descendants().filter(|n| n.is_element() && n.tag_name().name() == "ItemType") {
                    let Some(item_type) = item.attribute("Type") else { continue };
                    for verb in item.children().filter(|n| n.is_element() && n.tag_name().name() == "Verb") {
                        let Some(cls) = verb.attribute("Clsid")
                            .and_then(|s| GUID::try_from(s.trim_matches(['{', '}'])).ok()) else { continue };
                        commands.push(RegisteredCommand { item_type: item_type.into(),
                            verb: verb.attribute("Id").unwrap_or_default().into(), cls });
                    }
                }
            }
        }
        commands
    })
}

unsafe fn explorer_row(
    cmd: &IExplorerCommand,
    items: &IShellItemArray,
    view: &IShellView,
    commands: &mut Vec<IExplorerCommand>,
    depth: usize,
) -> Option<Row> {
    if depth >= 4 {
        return None;
    }
    if let Ok(site) = cmd.cast::<windows::Win32::System::Ole::IObjectWithSite>() {
        let _ = site.SetSite(view);
    }
    if !cmd.GetState(items, false).is_ok_and(|state| state & 3 == 0) {
        return None;
    }
    let title = shell_string(cmd.GetTitle(items).ok()?).replace('&', "");
    if title.is_empty() {
        return None;
    }
    let mut entry = row(&format!("ext{}", commands.len()), &title, "", "", false);
    entry.image = command_icon(cmd, items).unwrap_or_default();
    commands.push(cmd.clone());
    if let Ok(children) = cmd.EnumSubCommands() {
        for _ in 0..128 {
            let mut slot = [None];
            if children.Next(&mut slot, None).is_err() {
                break;
            }
            let Some(child) = slot[0].take() else { break };
            if let Some(mut row) = explorer_row(&child, items, view, commands, depth + 1) {
                if row.image.0.is_invalid() {
                    row.image = CopyIcon(entry.image.0).ok().map(Icon).unwrap_or_default();
                }
                entry.children.push(row);
            }
        }
    }
    entry.submenu = !entry.children.is_empty();
    Some(entry)
}

// Only promote commands present in this particular menu. Keep the original
// position as the dispatch key even when two extensions use the same verb.
fn promote(
    selection: bool,
    search: bool,
    folder: bool,
    verb: &str,
    title: &str,
    sub: bool,
) -> Option<(u8, &'static str, &'static str, &'static str)> {
    let text = title.trim_end_matches(['.', '…', ' ']).to_lowercase();
    let label = text.as_str();
    if folder
        && sub
        && matches!(
            label,
            "поделиться с" | "share with" | "give access to" | "предоставить доступ к"
        )
    {
        return None;
    }
    Some(if selection {
        match verb {
            "cut" => (100, "Вырезать", "\u{e8c6}", ""),
            "copy" => (101, "Копир.", "\u{e8c8}", ""),
            "rename" => (102, "Переим.", "\u{e8ac}", ""),
            "windows.modernshare" | "share" if !sub => (103, "Поделиться", "\u{e72d}", ""),
            "delete" => (104, "Удалить", "\u{e74d}", ""),
            "open" => (0, "Открыть", "\u{e8e5}", "Enter"),
            "opennewtab" => (1, "Открыть в новой вкладке", "\u{e8f1}", ""),
            "opennewwindow" => (2, "Открыть в новом окне", "\u{e8a7}", ""),
            "pintohome" => (3, "Закрепить на панели быстрого доступа", "\u{e718}", ""),
            "unpinfromhome" => (3, "Открепить от панели быстрого доступа", "\u{e77a}", ""),
            "pintostartscreen" | "unpinfromstartscreen" => (4, "", "\u{e718}", ""),
            "openprojectincodex" => (20, "", "", ""),
            "openterminalhere" => (22, "", "\u{e756}", ""),
            "openwith" | "openas" => (1, "Открыть с помощью", "\u{e8e5}", ""),
            "opencontaining" | "openfilelocation" => (4, "Расположение файла", "\u{e838}", ""),
            "copyaspath" => (7, "Копировать как путь", "\u{e71b}", "Ctrl+Shift+C"),
            "properties" => (8, "Свойства", "\u{e90f}", "Alt+Enter"),
            _ => match label {
                "открыть" | "open" => (0, "Открыть", "\u{e8e5}", "Enter"),
                "вырезать" | "cut" => (100, "Вырезать", "\u{e8c6}", ""),
                "копировать" | "copy" => (101, "Копир.", "\u{e8c8}", ""),
                "переименовать" | "rename" => (102, "Переим.", "\u{e8ac}", ""),
                "удалить" | "delete" => (104, "Удалить", "\u{e74d}", ""),
                "копировать как путь" | "copy as path" => {
                    (7, "Копировать как путь", "\u{e71b}", "Ctrl+Shift+C")
                }
                "свойства" | "properties" => (8, "Свойства", "\u{e90f}", "Alt+Enter"),
                "открыть с помощью" | "open with" => {
                    (1, "Открыть с помощью", "\u{e8e5}", "")
                }
                "отправить на мой телефон" | "send to my phone" => {
                    (2, "Отправить на мой телефон", "\u{e8ea}", "")
                }
                "поделиться" | "share" if !sub => (103, "Поделиться", "\u{e72d}", ""),
                "поделиться с" | "share with" | "give access to" | "предоставить доступ к"
                    if sub =>
                {
                    (3, "Поделиться с", "\u{e72d}", "")
                }
                "расположение файла" | "open file location" | "открыть расположение файла" => {
                    (4, "Расположение файла", "\u{e838}", "")
                }
                "добавить в избранное" | "add to favorites" => {
                    (5, "Добавить в избранное", "\u{e734}", "")
                }
                _ if label.starts_with("сжать до") || label.starts_with("compress to") => {
                    (6, "", "\u{f012}", "")
                }
                "открыть в новой вкладке" | "open in new tab" => {
                    (1, "", "\u{e8f1}", "")
                }
                "открыть в новом окне" | "open in new window" => {
                    (2, "", "\u{e8a7}", "")
                }
                "закрепить на панели быстрого доступа" | "pin to quick access" => {
                    (3, "", "\u{e718}", "")
                }
                "открепить от панели быстрого доступа" | "unpin from quick access" => {
                    (3, "", "\u{e77a}", "")
                }
                "закрепить на начальном экране"
                | "закрепить в меню \"пуск\""
                | "открепить от меню \"пуск\""
                | "pin to start"
                | "unpin from start" => (4, "", "\u{e718}", ""),
                "open project in chatgpt" => (20, "", "", ""),
                "открыть в терминале" | "open in terminal" => {
                    (22, "", "\u{e756}", "")
                }
                "winrar" | "7-zip" | "nanazip" => (21, "", "\u{f012}", ""),
                _ if label.contains("блокнот") || label.contains("notepad") => {
                    (23, "", "\u{e70f}", "")
                }
                _ => return None,
            },
        }
    } else {
        match label {
            "вид" | "view" => (0, "Вид", "\u{e8a9}", ""),
            "сортировка" | "sort by" | "упорядочить" => {
                (1, "Сортировка", "\u{e8cb}", "")
            }
            "группировка" | "group by" => (2, "Группировка", "\u{e902}", ""),
            _ if verb == "undo" || label.starts_with("отменить") || label.starts_with("undo ") => {
                (10, "", "\u{e7a7}", "Ctrl+Z")
            }
            _ if search
                && (verb == "savesearch"
                    || label.starts_with("сохранить условия поиска")
                    || label == "save search") =>
            {
                (11, "Сохранить условия поиска", "\u{e74e}", "")
            }
            _ if !search => match verb {
                "refresh" => (3, "Обновить", "\u{e72c}", "F5"),
                "paste" => (12, "Вставить", "\u{e77f}", "Ctrl+V"),
                "properties" => (14, "Свойства", "\u{e90f}", "Alt+Enter"),
                _ if sub && matches!(label, "создать" | "new") => {
                    (13, "Создать", "\u{e710}", "")
                }
                _ => return None,
            },
            _ => return None,
        }
    })
}

unsafe fn item(menu: HMENU, pos: u32) -> Result<MENUITEMINFOW> {
    let mut info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_ID | MIIM_SUBMENU | MIIM_STATE | MIIM_FTYPE,
        ..Default::default()
    };
    GetMenuItemInfoW(menu, pos, true, &mut info)?;
    Ok(info)
}

// Extensions such as WinRAR populate their submenu only after this notification.
// Keep its original position, and copy the Shell-owned bitmaps while it is alive.
unsafe fn submenu_rows(
    cm: &IContextMenu,
    menu: HMENU,
    position: u32,
    fallback: Option<&Icon>,
    depth: usize,
) -> Vec<Row> {
    if depth >= 4 {
        return Vec::new();
    }
    if let Ok(handler) = cm.cast::<IContextMenu3>() {
        let _ = handler.HandleMenuMsg2(
            WM_INITMENUPOPUP,
            WPARAM(menu.0 as usize),
            LPARAM(position as isize),
            None,
        );
    } else if let Ok(handler) = cm.cast::<IContextMenu2>() {
        let _ = handler.HandleMenuMsg(
            WM_INITMENUPOPUP,
            WPARAM(menu.0 as usize),
            LPARAM(position as isize),
        );
    }
    let mut rows = Vec::new();
    for pos in 0..GetMenuItemCount(Some(menu)).max(0).min(128) as u32 {
        let Ok(info) = item(menu, pos) else { continue };
        if info.fType.contains(MFT_SEPARATOR) {
            if !rows.is_empty() && rows.last().is_some_and(|r: &Row| !r.title.is_empty()) {
                rows.push(Row::default());
            }
            continue;
        }
        if info.fState.0 & MFS_DISABLED.0 != 0 {
            continue;
        }
        let sub = !info.hSubMenu.is_invalid();
        if !sub && !(FIRST..=LAST).contains(&info.wID) {
            continue;
        }
        let title = menu_title(menu, pos);
        if title.is_empty() {
            continue;
        }
        let mut entry = row(&format!("native{}", info.wID), &title, "", "", sub);
        entry.image = menu_image(menu, pos)
            .or_else(|| fallback.and_then(|i| CopyIcon(i.0).ok().map(Icon)))
            .unwrap_or_default();
        if sub {
            entry.children = submenu_rows(cm, info.hSubMenu, pos, fallback, depth + 1);
            if entry.children.is_empty() {
                continue;
            }
        }
        rows.push(entry);
    }
    while rows.last().is_some_and(|r| r.title.is_empty()) {
        rows.pop();
    }
    rows
}

pub(crate) unsafe fn compress(
    items: &IShellItemArray,
    ext: &'static str,
    format: &'static str,
) -> Result<()> {
    use std::{fs::File, io, os::windows::process::CommandExt, path::PathBuf, process::Command};
    let mut paths = Vec::new();
    for i in 0..items.GetCount()? {
        let p = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
        use std::os::windows::ffi::OsStringExt;
        let path = PathBuf::from(std::ffi::OsString::from_wide(p.as_wide()));
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0.cast()));
        paths.push(path);
    }
    let Some(dir) = paths.first().and_then(|p| p.parent()) else {
        return Err(windows::Win32::Foundation::E_INVALIDARG.into());
    };
    let dir = dir.to_owned();
    if paths.iter().any(|p| p.parent() != Some(&dir)) {
        MessageBoxW(
            None,
            windows::core::w!("Выберите файлы из одной папки."),
            windows::core::w!("Сжатие"),
            MB_ICONINFORMATION,
        );
        return Ok(());
    }
    let base = if paths.len() == 1 && !paths[0].is_dir() {
        paths[0].file_stem()
    } else {
        paths[0].file_name()
    }
    .unwrap()
    .to_owned();
    std::thread::spawn(move || {
        let create = || -> io::Result<()> {
            let mut cmd = Command::new(
                PathBuf::from(
                    std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()),
                )
                .join("System32/tar.exe"),
            );
            cmd.current_dir(&dir)
                .creation_flags(0x08000000)
                .args(["-c", "--format", format, "-f", "-", "--"]);
            for path in paths {
                cmd.arg(PathBuf::from("./").join(path.file_name().unwrap()));
            }
            for n in 1.. {
                let mut name = base.clone();
                if n > 1 {
                    name.push(format!(" ({n})"));
                }
                name.push(format!(".{ext}"));
                let dest = dir.join(name);
                let file = match File::create_new(&dest) {
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    other => other?,
                };
                let result = cmd.stdout(file).output();
                drop(cmd);
                if result.as_ref().is_ok_and(|o| o.status.success()) {
                    return Ok(());
                }
                let _ = std::fs::remove_file(dest);
                return Err(io::Error::other(
                    String::from_utf8_lossy(&result?.stderr).into_owned(),
                ));
            }
            unreachable!()
        };
        if let Err(e) = create() {
            MessageBoxW(
                None,
                &windows::core::HSTRING::from(format!("Не удалось создать архив.\n{e}")),
                windows::core::w!("Сжатие"),
                MB_ICONERROR,
            );
        }
    });
    Ok(())
}

unsafe fn run(
    owner: HWND,
    browser: &IExplorerBrowser,
    screen: POINT,
    selection: bool,
    dark: bool,
    search: bool,
) -> Result<()> {
    let view: IShellView = browser.GetCurrentView()?;
    let cm: IContextMenu = view.GetItemObject(if selection {
        SVGIO_SELECTION
    } else {
        SVGIO_BACKGROUND
    })?;
    let menu = Menu(CreatePopupMenu()?);
    let flags = if selection {
        CMF_CANRENAME | CMF_EXTENDEDVERBS
    } else {
        CMF_NORMAL
    };
    let selected = if selection {
        view.cast::<IFolderView2>()?.GetSelection(false).ok()
    } else {
        None
    };
    use windows::Win32::System::SystemServices::*;
    let folder = selected.as_ref().is_some_and(|items| {
        items
            .GetAttributes(SIATTRIBFLAGS_AND, SFGAO_FOLDER)
            .is_ok_and(|attrs| attrs.contains(SFGAO_FOLDER))
    });
    let deferred = selected
        .as_ref()
        .filter(|items| items.GetCount().ok() == Some(1))
        .and_then(|items| {
            items
                .GetAttributes(
                    SIATTRIBFLAGS_AND,
                    SFGAO_FILESYSTEM
                        | SFGAO_FOLDER
                        | SFGAO_LINK
                        | SFGAO_CANRENAME
                        | SFGAO_CANDELETE
                        | SFGAO_CANCOPY
                        | SFGAO_CANMOVE
                        | SFGAO_HASPROPSHEET,
                )
                .ok()
        })
        .filter(|f| f.contains(SFGAO_FILESYSTEM) && f.0 & (SFGAO_FOLDER | SFGAO_LINK).0 == 0);
    let query = || -> Result<Vec<_>> {
        cm.QueryContextMenu(menu.0, 0, FIRST, LAST, flags).ok()?;
        let mut entries = Vec::new();
        for pos in 0..GetMenuItemCount(Some(menu.0)).max(0) as u32 {
            let Ok(info) = item(menu.0, pos) else {
                continue;
            };
            let sub = !info.hSubMenu.is_invalid();
            if info.fType.contains(MFT_SEPARATOR)
                || info.fState.0 & MFS_DISABLED.0 != 0
                || (!sub && !(FIRST..=LAST).contains(&info.wID))
            {
                continue;
            }
            let mut buf = [0; 512];
            let len = GetMenuStringW(menu.0, pos, Some(&mut buf), MF_BYPOSITION);
            let raw = String::from_utf16_lossy(&buf[..len.max(0) as usize]);
            let title = raw
                .split('\t')
                .next()
                .unwrap_or_default()
                .trim()
                .replace('&', "");
            let name = if sub {
                String::new()
            } else {
                verb(&cm, info.wID)
            };
            if let Some((rank, caption, icon, hint)) =
                promote(selection, search, folder, &name, &title, sub)
            {
                let caption = if caption.is_empty() { &title } else { caption };
                if !caption.is_empty() {
                    let mut entry = row(&pos.to_string(), caption, icon, hint, sub);
                    entry.image = menu_image(menu.0, pos)
                        .or_else(|| {
                            (title.eq_ignore_ascii_case("WinRAR"))
                                .then(|| rar_icon())
                                .flatten()
                        })
                        .unwrap_or_default();
                    if sub {
                        entry.children = submenu_rows(
                            &cm,
                            info.hSubMenu,
                            pos,
                            (!entry.image.0.is_invalid()).then_some(&entry.image),
                            0,
                        );
                    }
                    entries.push((rank, entry));
                }
            }
        }
        Ok(entries)
    };
    // Resolve a standard file action against the captured Shell menu only on use.
    let mut entries = if let Some(attrs) = deferred {
        let mut entries = Vec::new();
        for (verb, title, sub, required) in [
            ("open", "", false, SFGAO_FILESYSTEM),
            ("openwith", "", true, SFGAO_FILESYSTEM),
            ("", "share with", true, SFGAO_FILESYSTEM),
            ("", "add to favorites", false, SFGAO_FILESYSTEM),
            ("copyaspath", "", false, SFGAO_FILESYSTEM),
            ("properties", "", false, SFGAO_HASPROPSHEET),
            ("cut", "", false, SFGAO_CANMOVE),
            ("copy", "", false, SFGAO_CANCOPY),
            ("rename", "", false, SFGAO_CANRENAME),
            ("share", "", false, SFGAO_FILESYSTEM),
            ("delete", "", false, SFGAO_CANDELETE),
        ] {
            if !attrs.contains(required) {
                continue;
            }
            if let Some((rank, caption, icon, hint)) =
                promote(true, search, false, verb, title, sub)
            {
                entries.push((rank, row(&format!("shell{rank}"), caption, icon, hint, sub)));
            }
        }
        entries
    } else {
        query()?
    };
    // These are real RustExplorer operations. The stock verbs can be omitted by
    // the embedded Shell view because they are marked OnlyInBrowserWindow.
    if folder
        && selected
            .as_ref()
            .is_some_and(|items| items.GetCount().ok() == Some(1))
    {
        for (rank, id, title, glyph) in [
            (1, "app:newtab", "Открыть в новой вкладке", "\u{e8f1}"),
            (2, "app:newwindow", "Открыть в новом окне", "\u{e8a7}"),
        ] {
            if let Some((_, entry)) = entries.iter_mut().find(|(r, _)| *r == rank) {
                entry.id = id.into();
                entry.title = title.into();
                entry.submenu = false;
                entry.children.clear();
            } else {
                entries.push((rank, row(id, title, glyph, "", false)));
            }
        }
    }
    if !selection {
        for (rank, id, title, icon) in [
            (0, "view", "Вид", "\u{e8a9}"),
            (1, "sort", "Сортировка", "\u{e8cb}"),
        ] {
            if !entries.iter().any(|(r, _)| *r == rank) {
                entries.push((rank, row(id, title, icon, "", true)));
            }
        }
    }
    let mut extensions = Vec::new();
    if let Some(items) = &selected {
        use windows::{core::GUID, Win32::System::Com::*};
        if let Some((_, open)) = entries.iter_mut().find(|(rank, _)| *rank == 0) {
            if let Ok(p) = items
                .GetItemAt(0)
                .and_then(|i| i.GetDisplayName(SIGDN_FILESYSPATH))
            {
                let path = shell_string(p);
                open.image = if folder {
                    let explorer = std::env::var_os("WINDIR")
                        .map(std::path::PathBuf::from)
                        .map(|root| root.join("explorer.exe"))
                        .map(|path| small_icon(&path.to_string_lossy()));
                    explorer
                        .filter(|icon| !icon.0.is_invalid())
                        .unwrap_or_else(|| small_icon(&path))
                } else {
                    std::path::Path::new(&path)
                        .extension()
                        .and_then(|e| e.to_str())
                        .and_then(|e| association_icon(&format!(".{e}")))
                        .unwrap_or_else(|| small_icon(&path))
                };
            }
        }
        for (rank, cls, title, glyph) in [
            (
                2,
                GUID::from_u128(0x2f788d0f_1317_441b_86d2_4725301bd49d),
                "Отправить на мой телефон",
                "\u{e8ea}",
            ),
            (
                6,
                GUID::from_u128(0x7ae6900f_6eb0_44a2_9ca1_db2f7ef352af),
                "Сжать до...",
                "\u{f012}",
            ),
            (
                21,
                GUID::from_u128(0xb41db860_64e4_11d2_9906_e49fadc173ca),
                "WinRAR",
                "\u{f012}",
            ),
            (
                23,
                GUID::from_u128(0xca6cc9f1_867a_481e_951e_a28c5e4f01ea),
                "Изменить в Блокноте",
                "\u{e70f}",
            ),
        ] {
            if entries
                .iter()
                .any(|(k, r)| r.title == title || (*k == rank && rank < 10))
            {
                continue;
            }
            let Ok(cmd) = CoCreateInstance::<_, IExplorerCommand>(&cls, None, CLSCTX_ALL) else {
                continue;
            };
            if cmd.GetState(items, false).is_ok_and(|v| v & 3 != 0) {
                continue;
            }
            let id = format!("ext{}", extensions.len());
            let mut entry = row(&id, title, glyph, "", matches!(rank, 6 | 21));
            entry.image=command_icon(&cmd,items).or_else(||match rank {
                21=>rar_icon(),
                23=>Some(small_icon("::{4234d49b-0245-4df3-b780-3893943456e1}\\Microsoft.WindowsNotepad_8wekyb3d8bbwe!App")),
                _=>None,
            }).unwrap_or_default();
            if rank == 21 {
                if let Ok(children) = cmd.EnumSubCommands() {
                    loop {
                        let mut slot = [None];
                        if children.Next(&mut slot, None).is_err() {
                            break;
                        }
                        let Some(child) = slot[0].take() else { break };
                        if child.GetState(items, false).is_ok_and(|v| v & 3 != 0) {
                            continue;
                        }
                        let Ok(label) = child.GetTitle(items) else {
                            continue;
                        };
                        let text = shell_string(label).replace('&', "");
                        if text.is_empty() {
                            continue;
                        }
                        let mut option = row(
                            &format!("ext{}", extensions.len() + 1),
                            &text,
                            "",
                            "",
                            false,
                        );
                        option.image = command_icon(&child, items)
                            .or_else(|| CopyIcon(entry.image.0).ok().map(Icon))
                            .unwrap_or_default();
                        entry.children.push(option);
                        extensions.push(child);
                    }
                }
            }
            entries.push((rank, entry));
            extensions.insert(id[3..].parse().unwrap(), cmd);
        }
        let mut seen = Vec::new();
        for registered in registered_commands() {
            let applies = match registered.item_type.as_str() {
                "Directory" | "Folder" => folder,
                "AllFilesystemObjects" => true,
                "*" => !folder,
                _ => false,
            };
            if !applies || seen.contains(&registered.cls) {
                continue;
            }
            let Ok(cmd) =
                CoCreateInstance::<_, IExplorerCommand>(&registered.cls, None, CLSCTX_ALL)
            else {
                continue;
            };
            let Some(entry) = explorer_row(&cmd, items, &view, &mut extensions, 0) else {
                continue;
            };
            seen.push(registered.cls);
            // Keep populated legacy cascades (notably WinRAR), but prefer a live
            // packaged command over a stale classic executable registration.
            if entries
                .iter()
                .any(|(_, r)| r.title.eq_ignore_ascii_case(&entry.title) && !r.children.is_empty())
            {
                continue;
            }
            entries.retain(|(_, r)| !r.title.eq_ignore_ascii_case(&entry.title));
            let rank = if registered.verb.eq_ignore_ascii_case("OpenTerminalHere") {
                22
            } else if entry.title.eq_ignore_ascii_case("WinRAR") {
                21
            } else {
                20
            };
            entries.push((rank, entry));
        }
        if search && !entries.iter().any(|(k, _)| *k == 4) {
            entries.push((
                4,
                row("locate", "Расположение файла", "\u{e838}", "", false),
            ));
        }
        if !entries.iter().any(|(k, _)| *k == 0) {
            if let Some((_, r)) = entries.iter_mut().find(|(k, _)| *k == 1) {
                r.hint = "Enter".into();
            }
        }
    }
    entries.sort_by_key(|(rank, _)| *rank);
    let mut rows = Vec::new();
    let mut bottom = Vec::new();
    let mut group = 0;
    for (rank, entry) in entries {
        if rank >= 100 {
            if !bottom.iter().any(|r: &Row| r.title == entry.title) {
                bottom.push(entry);
            }
            continue;
        }
        if !rows.is_empty() && group != rank / 10 {
            rows.push(row("", "", "", "", false));
        }
        group = rank / 10;
        rows.push(entry);
    }
    if !rows.is_empty() {
        rows.push(row("", "", "", "", false));
    }
    rows.push(row(
        "more",
        "Показать дополнительные параметры",
        "\u{e8a7}",
        "",
        false,
    ));
    let Some(choice) = popup::show(owner, screen, &rows, &bottom, dark) else {
        return Ok(());
    };
    if let Some(id) = choice
        .strip_prefix("native")
        .and_then(|s| s.parse::<u32>().ok())
    {
        if (FIRST..=LAST).contains(&id) {
            return invoke_id(owner, screen, &cm, id);
        }
    }
    if let Some(items) = &selected {
        if matches!(choice.as_str(), "app:newtab" | "app:newwindow") {
            let path = shell_string(
                items
                    .GetItemAt(0)?
                    .GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)?,
            );
            if choice == "app:newtab" {
                return crate::with(|a| a.add(path))
                    .unwrap_or_else(|| Err(windows::Win32::Foundation::E_UNEXPECTED.into()));
            }
            std::process::Command::new(std::env::current_exe()?)
                .arg(path)
                .spawn()?;
            return Ok(());
        }
        if choice == "locate" {
            let item = items.GetItemAt(0)?;
            let p = SHGetIDListFromObject(&item)?;
            let result = SHOpenFolderAndSelectItems(p, None, 0);
            windows::Win32::System::Com::CoTaskMemFree(Some(p.cast()));
            return result;
        }
        if let Some(cmd) = choice
            .strip_prefix("ext")
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|i| extensions.get(i))
        {
            if let Ok(site) = cmd.cast::<windows::Win32::System::Ole::IObjectWithSite>() {
                let _ = site.SetSite(&view);
            }
            if rows
                .iter()
                .any(|r| r.id == choice && r.title == "Сжать до...")
            {
                use windows::{core::GUID, Win32::System::Com::*};
                let mut options = Vec::new();
                let mut actions = Vec::new();
                for (cls, title) in [
                    (0x9c07355e_c50a_45d2_b4a3_0a8235f8047f, "ZIP"),
                    (0x21def7e5_832f_44d1_9109_e1161753b062, "7z"),
                    (0x3da1a190_b430_49f5_86bf_765d29f7b9f0, "TAR"),
                    (
                        0x812ee37b_5065_4c14_b0d1_a2266454b0c1,
                        "Дополнительные параметры",
                    ),
                ] {
                    let Ok(action) = CoCreateInstance::<_, IExplorerCommand>(
                        &GUID::from_u128(cls),
                        None,
                        CLSCTX_ALL,
                    ) else {
                        continue;
                    };
                    if action.GetState(items, false).is_ok_and(|v| v & 3 != 0) {
                        continue;
                    }
                    let name = action
                        .GetTitle(items)
                        .ok()
                        .and_then(|p| {
                            let text = p.to_string().ok();
                            CoTaskMemFree(Some(p.0.cast()));
                            text
                        })
                        .unwrap_or_else(|| title.into());
                    options.push(row(
                        &actions.len().to_string(),
                        &name.replace('&', ""),
                        "\u{f012}",
                        "",
                        false,
                    ));
                    actions.push((title, action));
                }
                if !options.is_empty() {
                    if let Some((title, action)) = popup::show(owner, screen, &options, &[], dark)
                        .and_then(|s| s.parse::<usize>().ok())
                        .and_then(|i| actions.get(i))
                    {
                        match *title {
                            "ZIP" => return compress(items, "zip", "zip"),
                            "7z" => return compress(items, "7z", "7zip"),
                            "TAR" => return compress(items, "tar", "pax"),
                            _ => {}
                        }
                        if let Ok(site) =
                            action.cast::<windows::Win32::System::Ole::IObjectWithSite>()
                        {
                            let _ = site.SetSite(&view);
                        }
                        return action.Invoke(items, None);
                    }
                    return Ok(());
                }
            }
            if let Ok(children) = cmd.EnumSubCommands() {
                let mut commands = Vec::new();
                let mut options = Vec::new();
                loop {
                    let mut slot = [None];
                    if children.Next(&mut slot, None).is_err() {
                        break;
                    }
                    let Some(child) = slot[0].take() else { break };
                    if child.GetState(items, false).is_ok_and(|v| v & 3 != 0) {
                        continue;
                    }
                    let Ok(label) = child.GetTitle(items) else {
                        continue;
                    };
                    let text = label.to_string().unwrap_or_default().replace('&', "");
                    windows::Win32::System::Com::CoTaskMemFree(Some(label.0.cast()));
                    if text.is_empty() {
                        continue;
                    }
                    options.push(row(&commands.len().to_string(), &text, "", "", false));
                    commands.push(child);
                }
                if !options.is_empty() {
                    if let Some(action) = popup::show(owner, screen, &options, &[], dark)
                        .and_then(|s| s.parse::<usize>().ok())
                        .and_then(|i| commands.get(i))
                    {
                        return action.Invoke(items, None);
                    }
                    return Ok(());
                }
            }
            return cmd.Invoke(items, None);
        }
    }
    let choice = if deferred.is_some() {
        let rank = choice
            .strip_prefix("shell")
            .and_then(|s| s.parse::<u8>().ok());
        if rank == Some(102) {
            return crate::commands::rename(owner, &view.cast::<IFolderView2>()?);
        }
        let full = query()?;
        full.into_iter()
            .find(|(k, _)| Some(*k) == rank)
            .map(|(_, r)| r.id)
            .unwrap_or_else(|| "more".into())
    } else {
        choice
    };
    let id = match choice.as_str() {
        "view" | "sort" => return crate::commands::run(owner, browser, &choice, screen),
        "more" => track(owner, screen, &cm, menu.0, 0),
        _ => {
            let Ok(pos) = choice.parse() else {
                return Ok(());
            };
            let info = item(menu.0, pos)?;
            if info.hSubMenu.is_invalid() {
                info.wID
            } else {
                let children = submenu_rows(&cm, info.hSubMenu, pos, None, 0);
                if children.is_empty() {
                    track(owner, screen, &cm, info.hSubMenu, pos)
                } else {
                    popup::show(owner, screen, &children, &[], dark)
                        .and_then(|id| id.strip_prefix("native")?.parse().ok())
                        .unwrap_or(0)
                }
            }
        }
    };
    if !(FIRST..=LAST).contains(&id) {
        return Ok(());
    }
    if selection
        && (verb(&cm, id) == "rename"
            || bottom
                .iter()
                .any(|r| r.id == choice && r.title == "Переим."))
    {
        return crate::commands::rename(owner, &view.cast::<IFolderView2>()?);
    }
    invoke_id(owner, screen, &cm, id)
}

unsafe fn invoke_id(owner: HWND, screen: POINT, cm: &IContextMenu, id: u32) -> Result<()> {
    let offset = (id - FIRST) as usize;
    let invoke = CMINVOKECOMMANDINFOEX {
        cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
        fMask: CMIC_MASK_PTINVOKE | SEE_MASK_UNICODE,
        hwnd: owner,
        lpVerb: PCSTR(offset as *const u8),
        lpVerbW: PCWSTR(offset as *const u16),
        nShow: SW_SHOWNORMAL.0,
        ptInvoke: screen,
        ..Default::default()
    };
    cm.InvokeCommand((&invoke as *const CMINVOKECOMMANDINFOEX).cast())
}

unsafe fn menu_title(menu: HMENU, pos: u32) -> String {
    let mut buf = [0; 512];
    let len = GetMenuStringW(menu, pos, Some(&mut buf), MF_BYPOSITION);
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
        .split('\t')
        .next()
        .unwrap_or_default()
        .trim()
        .replace('&', "")
}

// The Shell owns the menu bitmap. CreateIconIndirect copies it before the menu closes.
unsafe fn menu_image(menu: HMENU, pos: u32) -> Option<Icon> {
    use windows::Win32::Graphics::Gdi::*;
    let mut info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as _,
        fMask: MIIM_BITMAP,
        ..Default::default()
    };
    GetMenuItemInfoW(menu, pos, true, &mut info).ok()?;
    let color = info.hbmpItem;
    if color.is_invalid() || color.0 as usize <= 12 {
        return None;
    }
    let mut bm = BITMAP::default();
    if GetObjectW(
        color.into(),
        size_of::<BITMAP>() as _,
        Some(std::ptr::from_mut(&mut bm).cast()),
    ) == 0
    {
        return None;
    }
    let zeros = vec![0u8; ((bm.bmWidth + 15) / 16 * 2 * bm.bmHeight) as usize];
    let mask = CreateBitmap(bm.bmWidth, bm.bmHeight, 1, 1, Some(zeros.as_ptr().cast()));
    if mask.is_invalid() {
        return None;
    }
    let result = CreateIconIndirect(&ICONINFO {
        fIcon: true.into(),
        hbmColor: color,
        hbmMask: mask,
        ..Default::default()
    });
    let _ = DeleteObject(mask.into());
    result.ok().map(Icon)
}

pub unsafe fn new_menu(owner: HWND, view: &IShellView, screen: POINT, dark: bool) -> Result<bool> {
    let cm: IContextMenu = view.GetItemObject(SVGIO_BACKGROUND)?;
    let menu = Menu(CreatePopupMenu()?);
    cm.QueryContextMenu(menu.0, 0, FIRST, LAST, CMF_NORMAL)
        .ok()?;
    for pos in 0..GetMenuItemCount(Some(menu.0)).max(0) as u32 {
        let sub = item(menu.0, pos)?.hSubMenu;
        if sub.is_invalid()
            || !matches!(
                menu_title(menu.0, pos).to_lowercase().as_str(),
                "создать" | "new"
            )
        {
            continue;
        }
        let w = WPARAM(sub.0 as usize);
        let l = LPARAM(pos as isize);
        if let Ok(handler) = cm.cast::<IContextMenu3>() {
            let _ = handler.HandleMenuMsg2(WM_INITMENUPOPUP, w, l, None);
        } else if let Ok(handler) = cm.cast::<IContextMenu2>() {
            let _ = handler.HandleMenuMsg(WM_INITMENUPOPUP, w, l);
        }
        let mut rows = Vec::new();
        for index in 0..GetMenuItemCount(Some(sub)).max(0) as u32 {
            let info = item(sub, index)?;
            if !(FIRST..=LAST).contains(&info.wID)
                || info.fState.0 & MFS_DISABLED.0 != 0
                || info.fType.contains(MFT_SEPARATOR)
            {
                continue;
            }
            let title = menu_title(sub, index);
            if title.is_empty() {
                continue;
            }
            let mut option = row(&info.wID.to_string(), &title, "\u{e7c3}", "", false);
            option.image = menu_image(sub, index).unwrap_or_default();
            rows.push(option);
        }
        if rows.is_empty() {
            return Ok(false);
        }
        if let Some(id) = popup::toolbar(owner, screen, &rows, dark, popup::Style::New)
            .and_then(|s| s.parse().ok())
        {
            invoke_id(owner, screen, &cm, id)?;
        }
        return Ok(true);
    }
    Ok(false)
}

pub unsafe fn favorite(owner: HWND, view: &IShellView, screen: POINT) -> Result<()> {
    let cm: IContextMenu = view.GetItemObject(SVGIO_SELECTION)?;
    let menu = Menu(CreatePopupMenu()?);
    cm.QueryContextMenu(menu.0, 0, FIRST, LAST, CMF_EXTENDEDVERBS)
        .ok()?;
    for pos in 0..GetMenuItemCount(Some(menu.0)).max(0) as u32 {
        let info = item(menu.0, pos)?;
        if (FIRST..=LAST).contains(&info.wID)
            && matches!(
                menu_title(menu.0, pos).to_lowercase().as_str(),
                "добавить в избранное"
                    | "add to favorites"
                    | "удалить из избранного"
                    | "remove from favorites"
            )
        {
            return invoke_id(owner, screen, &cm, info.wID);
        }
    }
    Err(windows::Win32::Foundation::E_NOTIMPL.into())
}

/// Called on the browser's STA with a screen-space anchor.
pub unsafe fn show(
    owner: HWND,
    browser: &IExplorerBrowser,
    screen: POINT,
    selection: bool,
    dark: bool,
    search: bool,
) {
    if let Err(error) = run(owner, browser, screen, selection, dark, search) {
        eprintln!("Shell context menu: {error}");
    }
}
