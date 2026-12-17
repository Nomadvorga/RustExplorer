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
        disabled: false,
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
    thread_local! {
        static ICONS: std::cell::RefCell<Vec<(String, std::time::Instant, Icon)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    if let Some(icon) = ICONS.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|(key, at, _)| key == reference && at.elapsed().as_secs() < 60)
            .and_then(|(_, _, image)| CopyIcon(image.0).ok())
            .map(Icon)
    }) {
        return Some(icon);
    }
    let key = reference.to_owned();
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
    if icon.0.is_invalid() {
        return None;
    }
    if let Ok(copy) = CopyIcon(icon.0) {
        ICONS.with(|cache| {
            let mut cache = cache.borrow_mut();
            cache.retain(|(old, at, _)| old != &key && at.elapsed().as_secs() < 60);
            if cache.len() >= 128 {
                cache.remove(0);
            }
            cache.push((key, std::time::Instant::now(), Icon(copy)));
        });
    }
    Some(icon)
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
    registry_value(
        windows::Win32::System::Registry::HKEY_CLASSES_ROOT,
        key,
        value,
    )
}

unsafe fn registry_value(
    root: windows::Win32::System::Registry::HKEY,
    key: &str,
    value: &str,
) -> Option<String> {
    use windows::Win32::System::Registry::*;
    let mut buf = [0u16; 4096];
    let mut bytes = std::mem::size_of_val(&buf) as u32;
    RegGetValueW(
        root,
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

#[derive(Clone)]
struct RegisteredCommand {
    item_type: String,
    verb: String,
    cls: GUID,
}

// Read the current user's installed declarations, not guessed product CLSIDs or
// executable command lines. Cache metadata only; COM objects stay on this STA.
unsafe fn registered_commands(types: &[String]) -> Vec<RegisteredCommand> {
    // Only declaration metadata is cached. Selection, command state and COM
    // objects are always resolved again on the menu's STA.
    thread_local! {
        static PACKAGES: std::cell::RefCell<Option<(std::time::Instant, Vec<RegisteredCommand>)>> = const { std::cell::RefCell::new(None) };
    }
    let mut declared = Vec::new();
    // Windows owns these command identities and their current implementations.
    // Resolve the registered handler rather than embedding OS/product CLSIDs.
    for name in [
        "Windows.SendToMyPhone",
        "Windows.ModernShare",
        "Windows.CompressTo",
    ] {
        if let Some(cls) = registry_value(
            windows::Win32::System::Registry::HKEY_LOCAL_MACHINE,
            &format!(
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\CommandStore\shell\{name}"
            ),
            "ExplorerCommandHandler",
        )
        .and_then(|s| GUID::try_from(s.trim_matches(['{', '}'])).ok())
        {
            declared.push(RegisteredCommand {
                item_type: "*".into(),
                verb: name.into(),
                cls,
            });
        }
    }
    for item_type in types {
        for root in [
            format!(r"{item_type}\shell"),
            format!(r"SystemFileAssociations\{item_type}\shell"),
        ] {
            for verb in registry_keys(&root) {
                if let Some(cls) =
                    registry_string(&format!(r"{root}\{verb}"), "ExplorerCommandHandler")
                        .and_then(|s| GUID::try_from(s.trim_matches(['{', '}'])).ok())
                {
                    declared.push(RegisteredCommand {
                        item_type: item_type.clone(),
                        verb,
                        cls,
                    });
                }
            }
        }
    }
    let packages = PACKAGES.with(|cache| {
        if let Some((at, entries)) = cache.borrow().as_ref() {
            if at.elapsed().as_secs() < 60 { return entries.clone(); }
        }
        let mut commands = Vec::new();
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
        *cache.borrow_mut() = Some((std::time::Instant::now(), commands.clone()));
        commands
    });
    declared.extend(packages.into_iter().filter(|entry| {
        types
            .iter()
            .any(|kind| kind.eq_ignore_ascii_case(&entry.item_type))
    }));
    declared
}

unsafe fn selection_types(items: &IShellItemArray, folder: bool) -> Vec<String> {
    let mut types = vec!["AllFilesystemObjects".into()];
    if folder {
        types.extend(["Folder".into(), "Directory".into()]);
        return types;
    }
    types.push("*".into());
    let mut common: Option<Vec<String>> = None;
    for index in 0..items.GetCount().unwrap_or(0) {
        let mut item_types = Vec::new();
        if let Ok(path) = items
            .GetItemAt(index)
            .and_then(|item| item.GetDisplayName(SIGDN_FILESYSPATH))
        {
            let path = shell_string(path);
            if let Some(ext) = std::path::Path::new(&path)
                .extension()
                .and_then(|s| s.to_str())
            {
                let ext = format!(".{}", ext.to_lowercase());
                for value in [
                    registry_string(&ext, ""),
                    registry_string(&ext, "PerceivedType"),
                ] {
                    if let Some(value) = value {
                        item_types.push(value);
                    }
                }
                let mut value = [0u16; 1024];
                let mut length = value.len() as u32;
                if AssocQueryStringW(
                    ASSOCF_NONE,
                    ASSOCSTR_PROGID,
                    &HSTRING::from(&ext),
                    PCWSTR::null(),
                    Some(PWSTR(value.as_mut_ptr())),
                    &mut length,
                )
                .is_ok()
                {
                    if let Ok(prog) = PCWSTR(value.as_ptr()).to_string() {
                        item_types.push(prog);
                    }
                }
                item_types.push(ext);
            }
        }
        if let Some(common) = &mut common {
            common.retain(|kind| item_types.iter().any(|s| s.eq_ignore_ascii_case(kind)));
        } else {
            common = Some(item_types);
        }
    }
    types.extend(common.unwrap_or_default());
    types
}

struct ExplorerCommand {
    command: IExplorerCommand,
    ancestors: Vec<IExplorerCommand>,
}

impl ExplorerCommand {
    unsafe fn enabled(&self, items: &IShellItemArray) -> bool {
        self.ancestors.iter().chain([&self.command]).all(|cmd| {
            cmd.GetState(items, false)
                .is_ok_and(|state| state & (ECS_DISABLED.0 | ECS_HIDDEN.0) as u32 == 0)
        })
    }

    unsafe fn invoke(&self, items: &IShellItemArray) -> Result<()> {
        if self.enabled(items) {
            self.command.Invoke(items, None)
        } else {
            Ok(())
        }
    }
}

unsafe fn explorer_row(
    cmd: &IExplorerCommand,
    items: &IShellItemArray,
    view: Option<&IShellView>,
    commands: &mut Vec<ExplorerCommand>,
    ancestors: &[IExplorerCommand],
) -> Option<Row> {
    if ancestors.len() >= 4 {
        return None;
    }
    if let (Some(view), Ok(site)) = (
        view,
        cmd.cast::<windows::Win32::System::Ole::IObjectWithSite>(),
    ) {
        let _ = site.SetSite(view);
    }
    let state = cmd.GetState(items, false).ok()?;
    if state & ECS_HIDDEN.0 as u32 != 0 {
        return None;
    }
    let title = shell_string(cmd.GetTitle(items).ok()?).replace('&', "");
    if title.is_empty() {
        return None;
    }
    let mut entry = row(&format!("ext{}", commands.len()), &title, "", "", false);
    entry.disabled = state & ECS_DISABLED.0 as u32 != 0;
    entry.checked = state & ECS_CHECKED.0 as u32 != 0;
    entry.submenu = cmd.GetFlags().unwrap_or(0) & ECF_HASSUBCOMMANDS.0 as u32 != 0;
    entry.image = command_icon(cmd, items).unwrap_or_default();
    commands.push(ExplorerCommand {
        command: cmd.clone(),
        ancestors: ancestors.to_vec(),
    });
    if !entry.disabled {
        entry.children = explorer_children(cmd, items, view, commands, ancestors);
        for child in &mut entry.children {
            if child.image.0.is_invalid() {
                child.image = CopyIcon(entry.image.0).ok().map(Icon).unwrap_or_default();
            }
        }
    }
    entry.submenu |= !entry.children.is_empty();
    Some(entry)
}

unsafe fn explorer_children(
    cmd: &IExplorerCommand,
    items: &IShellItemArray,
    view: Option<&IShellView>,
    commands: &mut Vec<ExplorerCommand>,
    ancestors: &[IExplorerCommand],
) -> Vec<Row> {
    if !cmd
        .GetState(items, false)
        .is_ok_and(|state| state & (ECS_DISABLED.0 | ECS_HIDDEN.0) as u32 == 0)
    {
        return Vec::new();
    }
    let mut parents = ancestors.to_vec();
    parents.push(cmd.clone());
    let mut rows = Vec::new();
    if parents.len() >= 4 {
        return rows;
    }
    if let Ok(children) = cmd.EnumSubCommands() {
        for _ in 0..128 {
            let mut slot = [None];
            if children.Next(&mut slot, None).is_err() {
                break;
            }
            let Some(child) = slot[0].take() else { break };
            if let Some(row) = explorer_row(&child, items, view, commands, &parents) {
                rows.push(row);
            }
        }
    }
    rows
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
                "сделать фоном рабочего стола" | "set as desktop background" => {
                    (4, "", "\u{e91b}", "")
                }
                "повернуть вправо" | "rotate right" => (4, "", "\u{e7ad}", ""),
                "повернуть влево" | "rotate left" => (4, "", "\u{e7ad}", ""),
                // Other classic handlers remain in the original live menu behind
                // More. Do not eagerly initialize Send To and unrelated cascades.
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
        let sub = !info.hSubMenu.is_invalid();
        if !sub && !(FIRST..=LAST).contains(&info.wID) {
            continue;
        }
        let title = menu_title(menu, pos);
        if title.is_empty() {
            continue;
        }
        let mut entry = row(&format!("native{}", info.wID), &title, "", "", sub);
        entry.disabled = info.fState.0 & MFS_DISABLED.0 != 0;
        entry.checked = info.fState.contains(MFS_CHECKED);
        entry.image = menu_image(menu, pos)
            .or_else(|| fallback.and_then(|i| CopyIcon(i.0).ok().map(Icon)))
            .unwrap_or_default();
        if sub && !entry.disabled {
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
    let started = std::time::Instant::now();
    crate::diagnostics::trace("Context: begin");
    let view: IShellView = browser.GetCurrentView()?;
    let cm: IContextMenu = view.GetItemObject(if selection {
        SVGIO_SELECTION
    } else {
        SVGIO_BACKGROUND
    })?;
    let selected = if selection {
        view.cast::<IFolderView2>()?.GetSelection(false).ok()
    } else {
        None
    };
    run_context(
        owner,
        Some(browser),
        Some(&view),
        cm,
        selected,
        screen,
        selection,
        dark,
        search,
        started,
    )
}

/// The only Shell objects a filesystem tab needs are temporary command objects
/// for an explicit user operation. No IExplorerBrowser or Shell list is created.
pub(crate) unsafe fn path_context(
    owner: HWND,
    root: &std::path::Path,
    paths: &[std::path::PathBuf],
) -> Result<(IContextMenu, Option<IShellItemArray>)> {
    if paths.is_empty() {
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(root.to_string_lossy().as_ref()), None)?;
        let folder: IShellFolder = item.BindToHandler(None, &BHID_SFObject)?;
        return Ok((folder.CreateViewObject(owner)?, None));
    }
    struct Ids(Vec<*mut Common::ITEMIDLIST>);
    impl Drop for Ids {
        fn drop(&mut self) {
            unsafe {
                for id in &self.0 {
                    windows::Win32::System::Com::CoTaskMemFree(Some((*id).cast()));
                }
            }
        }
    }
    let mut ids = Ids(Vec::with_capacity(paths.len()));
    for path in paths {
        let mut id = std::ptr::null_mut();
        SHParseDisplayName(
            &HSTRING::from(path.to_string_lossy().as_ref()),
            None,
            &mut id,
            0,
            None,
        )?;
        ids.0.push(id);
    }
    let pointers: Vec<_> = ids
        .0
        .iter()
        .map(|p| *p as *const Common::ITEMIDLIST)
        .collect();
    let items = SHCreateShellItemArrayFromIDLists(&pointers)?;
    let siblings = paths.iter().all(|path| path.parent() == paths[0].parent());
    let parent: IShellFolder = if siblings {
        SHBindToParent(pointers[0], None)?
    } else {
        SHGetDesktopFolder()?
    };
    let children: Vec<_> = if siblings {
        pointers
            .iter()
            .map(|id| ILFindLastID(*id).cast_const())
            .collect()
    } else {
        pointers
    };
    let cm = if paths.len() == 1 {
        parent.GetUIObjectOf::<IContextMenu>(owner, &children, None)?
    } else {
        selection_context(owner, parent, &children, &items)?
    };
    Ok((cm, Some(items)))
}

unsafe fn selection_context(
    owner: HWND,
    parent: IShellFolder,
    children: &[*const Common::ITEMIDLIST],
    items: &IShellItemArray,
) -> Result<IContextMenu> {
    use std::mem::ManuallyDrop;
    use windows::Win32::{System::Registry::*, System::SystemServices::SFGAO_FOLDER};
    struct Keys(Vec<HKEY>);
    impl Drop for Keys {
        fn drop(&mut self) {
            for key in &self.0 {
                unsafe {
                    let _ = RegCloseKey(*key);
                }
            }
        }
    }
    let folder = items
        .GetAttributes(SIATTRIBFLAGS_AND, SFGAO_FOLDER)
        .is_ok_and(|attrs| attrs.contains(SFGAO_FOLDER));
    let mut keys = Keys(Vec::new());
    // The item-array association handler describes only its first item. Supply
    // the shared association keys explicitly so every selected type participates
    // in loading legacy handlers, just as it does for IExplorerCommand below.
    // SHCreateDefaultContextMenu supports at most sixteen keys.
    for kind in selection_types(items, folder) {
        for path in [kind.clone(), format!(r"SystemFileAssociations\{kind}")] {
            if keys.0.len() == 16 {
                break;
            }
            let mut key = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CLASSES_ROOT,
                &HSTRING::from(path),
                None,
                KEY_READ,
                &mut key,
            )
            .is_ok()
            {
                keys.0.push(key);
            }
        }
    }
    let mut ids: Vec<_> = children.iter().map(|id| id.cast_mut()).collect();
    let mut definition = DEFCONTEXTMENU {
        hwnd: owner,
        psf: ManuallyDrop::new(Some(parent)),
        cidl: ids.len() as u32,
        apidl: ids.as_mut_ptr(),
        cKeys: keys.0.len() as u32,
        aKeys: keys.0.as_ptr(),
        ..Default::default()
    };
    let result = SHCreateDefaultContextMenu(&definition);
    ManuallyDrop::drop(&mut definition.psf);
    result
}

pub(crate) unsafe fn show_paths(
    owner: HWND,
    root: &std::path::Path,
    paths: &[std::path::PathBuf],
    screen: POINT,
    dark: bool,
    search: bool,
) -> Result<()> {
    let started = std::time::Instant::now();
    crate::diagnostics::trace("Context: begin paths");
    let (cm, items) = path_context(owner, root, paths)?;
    run_context(
        owner,
        None,
        None,
        cm,
        items,
        screen,
        !paths.is_empty(),
        dark,
        search,
        started,
    )
}

unsafe fn run_context(
    owner: HWND,
    browser: Option<&IExplorerBrowser>,
    view: Option<&IShellView>,
    cm: IContextMenu,
    selected: Option<IShellItemArray>,
    screen: POINT,
    selection: bool,
    dark: bool,
    search: bool,
    started: std::time::Instant,
) -> Result<()> {
    let menu = Menu(CreatePopupMenu()?);
    let flags = if selection {
        CMF_CANRENAME | CMF_ITEMMENU
    } else {
        CMF_NORMAL
    };
    use windows::Win32::System::SystemServices::*;
    let folder = selected.as_ref().is_some_and(|items| {
        items
            .GetAttributes(SIATTRIBFLAGS_AND, SFGAO_FOLDER)
            .is_ok_and(|attrs| attrs.contains(SFGAO_FOLDER))
    });
    let query = || -> Result<Vec<_>> {
        cm.QueryContextMenu(menu.0, 0, FIRST, LAST, flags).ok()?;
        let mut entries = Vec::new();
        for pos in 0..GetMenuItemCount(Some(menu.0)).max(0) as u32 {
            let Ok(info) = item(menu.0, pos) else {
                continue;
            };
            let sub = !info.hSubMenu.is_invalid();
            if info.fType.contains(MFT_SEPARATOR) || (!sub && !(FIRST..=LAST).contains(&info.wID)) {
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
                    entry.disabled = info.fState.0 & MFS_DISABLED.0 != 0;
                    entry.checked = info.fState.contains(MFS_CHECKED);
                    entry.image = menu_image(menu.0, pos)
                        .or_else(|| {
                            (title.eq_ignore_ascii_case("WinRAR"))
                                .then(|| rar_icon())
                                .flatten()
                        })
                        .unwrap_or_default();
                    if sub && !entry.disabled {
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
    // Resolve this selection against the live Shell menu once per invocation.
    let mut entries = query()?;
    crate::diagnostics::trace(format!(
        "Context: Shell menu {} rows in {:?}",
        entries.len(),
        started.elapsed()
    ));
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
        use windows::Win32::System::Com::*;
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
        let mut seen = Vec::new();
        let types = selection_types(items, folder);
        crate::diagnostics::trace(format!("Context: associations {types:?}"));
        for registered in registered_commands(&types) {
            if seen.contains(&registered.cls) {
                continue;
            }
            let Ok(cmd) =
                CoCreateInstance::<_, IExplorerCommand>(&registered.cls, None, CLSCTX_ALL)
            else {
                continue;
            };
            if let Ok(initializer) = cmd.cast::<IInitializeCommand>() {
                let _ = initializer.Initialize(&HSTRING::from(&registered.verb), None);
            }
            let Some(entry) = explorer_row(&cmd, items, view, &mut extensions, &[]) else {
                continue;
            };
            crate::diagnostics::trace(format!("Context: installed command {}", entry.title));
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
            let mut entry = entry;
            let rank = if registered.verb == "Windows.SendToMyPhone" {
                2
            } else if registered.verb == "Windows.ModernShare" {
                entry.title = "Поделиться".into();
                103
            } else if registered.verb == "Windows.CompressTo" {
                6
            } else if registered.verb.eq_ignore_ascii_case("OpenTerminalHere") {
                22
            } else if entry.title.eq_ignore_ascii_case("WinRAR") {
                21
            } else {
                20
            };
            if rank == 103 {
                entries.retain(|(old, _)| *old != rank);
            }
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
    for row in &rows {
        crate::diagnostics::trace(format!(
            "Context row: {} | {} | {} | disabled={}",
            row.id,
            row.title,
            row.children
                .iter()
                .map(|r| r.title.as_str())
                .collect::<Vec<_>>()
                .join("; "),
            row.disabled
        ));
    }
    crate::diagnostics::trace(format!("Context: ready in {:?}", started.elapsed()));
    let Some(choice) = popup::show(owner, screen, &rows, &bottom, dark) else {
        return Ok(());
    };
    crate::diagnostics::trace(format!("Context: choice {choice}"));
    if let Some(id) = choice
        .strip_prefix("native")
        .and_then(|s| s.parse::<u32>().ok())
    {
        if (FIRST..=LAST).contains(&id) {
            return invoke_id(owner, screen, &cm, menu.0, id);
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
            if browser.is_none() {
                if let Some(path) = crate::location::name(&item, SIGDN_FILESYSPATH) {
                    if let Some(parent) = std::path::Path::new(&path).parent() {
                        crate::with(|a| a.go(parent.to_string_lossy().into_owned(), 0));
                        return Ok(());
                    }
                }
            }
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
            if !cmd.enabled(items) {
                return Ok(());
            }
            if let (Some(view), Ok(site)) = (
                view,
                cmd.command
                    .cast::<windows::Win32::System::Ole::IObjectWithSite>(),
            ) {
                let _ = site.SetSite(view);
            }
            let mut commands = Vec::new();
            let options =
                explorer_children(&cmd.command, items, view, &mut commands, &cmd.ancestors);
            if !options.is_empty() {
                if let Some(action) = popup::show(owner, screen, &options, &[], dark)
                    .and_then(|s| s.strip_prefix("ext")?.parse::<usize>().ok())
                    .and_then(|i| commands.get(i))
                {
                    return action.invoke(items);
                }
                return Ok(());
            }
            return cmd.invoke(items);
        }
    }
    let id = match choice.as_str() {
        "view" | "sort" => {
            return if let Some(browser) = browser {
                crate::commands::run(owner, browser, &choice, screen)
            } else {
                crate::files::command(owner, &choice, screen)
            }
        }
        "more" => track(owner, screen, &cm, menu.0, 0),
        _ => {
            let Ok(pos) = choice.parse() else {
                return Ok(());
            };
            let info = item(menu.0, pos)?;
            if info.fState.0 & MFS_DISABLED.0 != 0 {
                return Ok(());
            }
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
    if !menu_command_enabled(menu.0, id) {
        return Ok(());
    }
    if selection
        && (verb(&cm, id) == "rename"
            || bottom
                .iter()
                .any(|r| r.id == choice && r.title == "Переим."))
    {
        return if let Some(view) = view {
            crate::commands::rename(owner, &view.cast::<IFolderView2>()?)
        } else {
            crate::files::command(owner, "rename", screen)
        };
    }
    invoke_id(owner, screen, &cm, menu.0, id)
}

// Check the live HMENU, including its ancestors, rather than trusting the copy
// painted before a handler had another chance to update command availability.
unsafe fn menu_command_enabled(menu: HMENU, id: u32) -> bool {
    unsafe fn find(menu: HMENU, id: u32, depth: usize) -> Option<bool> {
        if depth >= 32 {
            return None;
        }
        for pos in 0..GetMenuItemCount(Some(menu)).max(0) as u32 {
            let Ok(info) = item(menu, pos) else { continue };
            if info.fType.contains(MFT_SEPARATOR) {
                continue;
            }
            let enabled = info.fState.0 & MFS_DISABLED.0 == 0;
            if !info.hSubMenu.is_invalid() {
                if let Some(child) = find(info.hSubMenu, id, depth + 1) {
                    return Some(enabled && child);
                }
            } else if info.wID == id {
                return Some(enabled);
            }
        }
        None
    }
    (FIRST..=LAST).contains(&id) && find(menu, id, 0) == Some(true)
}

unsafe fn invoke_id(
    owner: HWND,
    screen: POINT,
    cm: &IContextMenu,
    menu: HMENU,
    id: u32,
) -> Result<()> {
    if !menu_command_enabled(menu, id) {
        return Ok(());
    }
    crate::diagnostics::trace(format!("Context: invoke {} ({id})", verb(cm, id)));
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
        let info = item(menu.0, pos)?;
        let sub = info.hSubMenu;
        if sub.is_invalid()
            || !matches!(
                menu_title(menu.0, pos).to_lowercase().as_str(),
                "создать" | "new"
            )
        {
            continue;
        }
        if info.fState.0 & MFS_DISABLED.0 != 0 {
            return Ok(true);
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
            if !(FIRST..=LAST).contains(&info.wID) || info.fType.contains(MFT_SEPARATOR) {
                continue;
            }
            let title = menu_title(sub, index);
            if title.is_empty() {
                continue;
            }
            let mut option = row(&info.wID.to_string(), &title, "\u{e7c3}", "", false);
            option.disabled = info.fState.0 & MFS_DISABLED.0 != 0;
            option.checked = info.fState.contains(MFS_CHECKED);
            option.image = menu_image(sub, index).unwrap_or_default();
            rows.push(option);
        }
        if rows.is_empty() {
            return Ok(false);
        }
        if let Some(id) = popup::toolbar(owner, screen, &rows, dark, popup::Style::New)
            .and_then(|s| s.parse().ok())
        {
            invoke_id(owner, screen, &cm, menu.0, id)?;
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
            return invoke_id(owner, screen, &cm, menu.0, info.wID);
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

#[cfg(test)]
mod tests;
