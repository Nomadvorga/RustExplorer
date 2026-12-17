use crate::popup::{self, Row, Style};
use windows::{
    core::{s, w, Error, Interface, Result, PCSTR, PSTR},
    Win32::{
        Foundation::{E_INVALIDARG, E_NOTIMPL, HWND, POINT, PROPERTYKEY},
        Graphics::Gdi::ScreenToClient,
        Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL},
        System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER},
        UI::{
            Shell::{PropertiesSystem::PSGetPropertyKeyFromName, *},
            WindowsAndMessaging::*,
        },
    },
};

struct Menu(HMENU);

impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

fn entry(id: &str, title: &str, icon: &str) -> Row {
    Row {
        id: id.into(),
        title: title.into(),
        icon: icon.into(),
        ..Default::default()
    }
}
fn option(id: &str, title: &str, checked: bool) -> Row {
    Row {
        checked,
        ..entry(id, title, "")
    }
}
fn branch(id: &str, title: &str, children: Vec<Row>) -> Row {
    Row {
        submenu: true,
        children,
        ..entry(id, title, "")
    }
}

unsafe fn current_folder(view: &IFolderView2) -> Result<IShellItem> {
    let folder: IPersistFolder2 = view.GetFolder()?;
    let pidl = folder.GetCurFolder()?;
    let item = SHCreateItemFromIDList(pidl);
    CoTaskMemFree(Some(pidl.cast()));
    item
}

unsafe fn is_home(view: &IFolderView2) -> Result<bool> {
    Ok(
        crate::location::name(&current_folder(view)?, SIGDN_DESKTOPABSOLUTEPARSING)
            .is_some_and(|path| path.eq_ignore_ascii_case(crate::HOME)),
    )
}

/// Custom views supply a visible name editor over the painted item.
pub(crate) unsafe fn rename(parent: HWND, view: &IFolderView2) -> Result<()> {
    if !is_home(view)? && crate::with(|a| a.h == parent && a.on_gallery()) != Some(true) {
        return view.DoRename();
    }
    crate::home::rename(parent, view)
}

unsafe fn create(parent: HWND, view: &IFolderView2, directory: bool) -> Result<()> {
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
    op.SetOwnerWindow(parent)?;
    op.SetOperationFlags(FOF_RENAMEONCOLLISION | FOF_ALLOWUNDO | FOFX_ADDUNDORECORD)?;
    let (attr, name) = if directory {
        (FILE_ATTRIBUTE_DIRECTORY, w!("Новая папка"))
    } else {
        (FILE_ATTRIBUTE_NORMAL, w!("Текстовый документ.txt"))
    };
    op.NewItem(&current_folder(view)?, attr.0, name, None, None)?;
    op.PerformOperations()
}

unsafe fn invoke(
    parent: HWND,
    shell: &IShellView,
    view: &IFolderView2,
    action: &str,
    verb: PCSTR,
) -> Result<()> {
    let context: IContextMenu = if matches!(action, "paste" | "undo") {
        shell.GetItemObject(SVGIO_BACKGROUND)?
    } else if view.ItemCount(SVGIO_SELECTION)? > 0 {
        shell.GetItemObject(SVGIO_SELECTION)?
    } else if matches!(action, "properties" | "pin" | "unpin") {
        current_folder(view)?.BindToHandler(None, &BHID_SFUIObject)?
    } else {
        return Ok(());
    };
    let menu = Menu(CreatePopupMenu()?);
    let flags = if action == "copypath" {
        CMF_EXTENDEDVERBS
    } else {
        CMF_NORMAL
    };
    context.QueryContextMenu(menu.0, 0, 1, 0x7fff, flags).ok()?;
    // The background Shell menu exposes Undo by command ID. Invoking its
    // display verb as a string can fall through to ShellExecute instead.
    let verb = if action == "undo" {
        let id =
            menu_verb(&context, menu.0, "undo").ok_or_else(|| Error::from_hresult(E_NOTIMPL))?;
        PCSTR((id - 1) as usize as *const u8)
    } else {
        verb
    };
    let mut command = CMINVOKECOMMANDINFO {
        cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
        hwnd: parent,
        lpVerb: verb,
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    let result = context.InvokeCommand(&command);
    if action == "share" && result.as_ref().is_err_and(|e| e.code() == E_INVALIDARG) {
        // Folder selections can expose only the classic sharing command.
        command.lpVerb = s!("Windows.Share");
        return context.InvokeCommand(&command);
    }
    result
}

unsafe fn sort_menu(parent: HWND, view: &IFolderView2, point: POINT, dark: bool) -> Result<()> {
    let mut keys = [PROPERTYKEY::default(); 4];
    for (key, name) in keys.iter_mut().zip([
        w!("System.ItemNameDisplay"),
        w!("System.DateModified"),
        w!("System.ItemTypeText"),
        w!("System.Size"),
    ]) {
        PSGetPropertyKeyFromName(name, key)?;
    }
    let mut columns = vec![SORTCOLUMN::default(); view.GetSortColumnCount()? as usize];
    if columns.is_empty() {
        columns.push(SORTCOLUMN {
            propkey: keys[0],
            direction: SORT_ASCENDING,
        });
    } else {
        view.GetSortColumns(&mut columns)?;
    }
    let first = columns[0];
    let mut fields: Vec<_> = keys
        .into_iter()
        .zip(["Имя", "Дата изменения", "Тип", "Размер"].map(String::from))
        .collect();
    if let Ok(manager) = view.cast::<IColumnManager>() {
        let mut visible = vec![
            PROPERTYKEY::default();
            manager.GetColumnCount(CM_ENUM_VISIBLE).unwrap_or(0) as usize
        ];
        if !visible.is_empty() && manager.GetColumns(CM_ENUM_VISIBLE, &mut visible).is_ok() {
            for key in visible {
                if fields.iter().any(|(k, _)| *k == key) {
                    continue;
                }
                let mut info = CM_COLUMNINFO {
                    cbSize: size_of::<CM_COLUMNINFO>() as _,
                    dwMask: CM_MASK_NAME.0 as _,
                    ..Default::default()
                };
                if manager.GetColumnInfo(&key, &mut info).is_ok() {
                    let name = String::from_utf16_lossy(
                        info.wszName.split(|v| *v == 0).next().unwrap_or_default(),
                    );
                    if !name.is_empty() {
                        fields.push((key, name))
                    }
                }
            }
        }
    }
    let mut group = PROPERTYKEY::default();
    let _ = view.GetGroupBy(&mut group, None);
    let mut groups = vec![option("ungroup", "(Нет)", group == PROPERTYKEY::default())];
    let mut rows = Vec::new();
    let mut extra = Vec::new();
    for (i, (key, title)) in fields.iter().enumerate() {
        groups.push(option(&format!("group:{i}"), title, *key == group));
        let row = option(&format!("sort:{i}"), title, *key == first.propkey);
        if i < 3 {
            rows.push(row)
        } else {
            extra.push(row)
        }
    }
    rows.extend([
        branch("extra", "Дополнительно", extra),
        Row::default(),
        option("asc", "По возрастанию", first.direction == SORT_ASCENDING),
        option("desc", "По убыванию", first.direction == SORT_DESCENDING),
        Row::default(),
        branch("group", "Группировать", groups),
    ]);
    let Some(choice) = popup::toolbar(parent, point, &rows, dark, Style::Sort) else {
        return Ok(());
    };
    match choice.as_str() {
        "ungroup" => return view.SetGroupBy(&PROPERTYKEY::default(), true),
        "asc" => columns[0].direction = SORT_ASCENDING,
        "desc" => columns[0].direction = SORT_DESCENDING,
        value if value.contains(':') => {
            let (kind, index) = value.split_once(':').unwrap();
            let Some((key, _)) = index.parse::<usize>().ok().and_then(|i| fields.get(i)) else {
                return Ok(());
            };
            if kind == "group" {
                return view.SetGroupBy(key, true);
            }
            columns.truncate(1);
            if first.propkey != *key {
                columns[0].propkey = *key;
                columns[0].direction = if *key == keys[1] || *key == keys[3] {
                    SORT_DESCENDING
                } else {
                    SORT_ASCENDING
                };
            }
        }
        _ => return Ok(()),
    }
    view.SetSortColumns(&columns)
}

const MODES: [(&str, &str, FOLDERVIEWMODE, i32); 8] = [
    ("Огромные значки", "\u{e7f4}", FVM_ICON, 256),
    ("Крупные значки", "\u{e8b9}", FVM_ICON, 96),
    ("Обычные значки", "\u{e8a9}", FVM_ICON, 48),
    ("Мелкие значки", "\u{f0e2}", FVM_SMALLICON, 16),
    ("Список", "\u{e8fd}", FVM_LIST, 16),
    ("Таблица", "\u{e700}", FVM_DETAILS, 16),
    ("Плитка", "\u{e8a5}", FVM_TILE, 48),
    ("Содержимое", "\u{ea37}", FVM_CONTENT, 32),
];

unsafe fn view_rows(view: &IFolderView2) -> Result<Vec<Row>> {
    let home = is_home(view)?;
    let mut mode = FOLDERVIEWMODE::default();
    let mut size = 0;
    if !home {
        view.GetViewModeAndIconSize(&mut mode, &mut size)?;
    }
    let (panel, nav) = crate::with(|a| (a.panel, a.side_visible)).unwrap_or((0, true));
    let mut rows = Vec::new();
    for (i, &(title, icon, layout, _)) in MODES.iter().enumerate().filter(|_| !home) {
        let checked = mode == layout
            && match i {
                0 => size > 96,
                1 => size > 48 && size <= 96,
                2 => size <= 48,
                _ => true,
            };
        rows.push(Row {
            checked,
            ..entry(&format!("mode:{i}"), title, icon)
        });
    }
    if !rows.is_empty() {
        rows.push(Row::default());
    }
    let mut show = vec![option("navigation", "Область навигации", nav)];
    if !home {
        let checks = view.GetCurrentFolderFlags()? & FWF_CHECKSELECT.0 as u32 != 0;
        show.push(option("checks", "Флажки элементов", checks));
    }
    rows.extend([
        Row {
            checked: panel == 1,
            ..entry("panel", "Область сведений", "\u{e8a1}")
        },
        Row {
            checked: panel == 2,
            ..entry("preview", "Область просмотра", "\u{e8a0}")
        },
        Row::default(),
        branch("show", "Показать", show),
    ]);
    Ok(rows)
}

unsafe fn menu_verb(context: &IContextMenu, menu: HMENU, expected: &str) -> Option<u32> {
    for position in 0..GetMenuItemCount(Some(menu)).max(0) as u32 {
        let id = GetMenuItemID(menu, position as i32);
        if !(1..=0x7fff).contains(&id) {
            continue;
        }
        let mut verb = [0u16; 260];
        if context
            .GetCommandString(
                (id - 1) as usize,
                GCS_VERBW,
                None,
                PSTR(verb.as_mut_ptr().cast()),
                verb.len() as u32,
            )
            .is_err()
            || String::from_utf16_lossy(verb.split(|v| *v == 0).next().unwrap_or_default())
                != expected
            || GetMenuState(menu, position, MF_BYPOSITION) & MFS_DISABLED.0 != 0
        {
            continue;
        }
        return Some(id);
    }
    None
}

unsafe fn undo_row(shell: &IShellView) -> Option<Row> {
    let context: IContextMenu = shell.GetItemObject(SVGIO_BACKGROUND).ok()?;
    let menu = Menu(CreatePopupMenu().ok()?);
    context
        .QueryContextMenu(menu.0, 0, 1, 0x7fff, CMF_NORMAL)
        .ok()
        .ok()?;
    menu_verb(&context, menu.0, "undo")?;
    // Explorer uses a short label here; the classic Shell menu can include
    // the whole operation name, which collides with the keyboard hint.
    Some(Row {
        hint: "Ctrl+Z".into(),
        ..entry("undo", "Отменить", "\u{e7a7}")
    })
}

unsafe fn more_rows(shell: &IShellView, view: &IFolderView2) -> Result<Vec<Row>> {
    let home = is_home(view)?;
    let (compact, pinned) =
        crate::with(|a| (a.width < 864, a.side.is_pinned(&a.tab().path))).unwrap_or_default();
    let mut rows = Vec::new();
    if compact {
        rows.push(Row {
            icon: "\u{e700}".into(),
            ..branch("view", "Просмотреть", view_rows(view)?)
        });
    }
    if home && crate::with(|a| !a.hits.iter().any(|(_, id)| id == "filter")).unwrap_or(false) {
        rows.push(entry("filter", "Фильтр", "\u{e71c}"));
    }
    if !home {
        if let Some(undo) = undo_row(shell) {
            rows.push(undo);
        }
    }
    if view.ItemCount(SVGIO_SELECTION)? > 0 {
        rows.push(entry("zip", "Сжать в ZIP-файл", "\u{f012}"));
        if crate::with(|a| a.can_share).unwrap_or(false) {
            rows.push(entry("favorite", "Добавить в избранное", "\u{e734}"));
        }
        rows.push(entry("copypath", "Скопировать путь", "\u{e71b}"));
    } else if pinned && !home {
        rows.push(entry(
            "unpin",
            "Открепить от панели быстрого доступа",
            "\u{e77a}",
        ));
    } else if !home {
        rows.push(entry(
            "pin",
            "Закрепить на панели быстрого доступа",
            "\u{e718}",
        ));
    }
    rows.extend([
        Row::default(),
        entry("selectall", "Выделить все", "\u{e8b3}"),
        entry("deselect", "Снять выделение", "\u{f0e2}"),
        entry("invert", "Обратить выделение", "\u{e8b4}"),
        Row::default(),
        entry("properties", "Свойства", "\u{e90f}"),
        entry("options", "Параметры", "\u{e713}"),
    ]);
    Ok(rows)
}

/// Call on the Explorer browser's UI thread with a screen-space popup anchor.
pub unsafe fn run(
    parent: HWND,
    browser: &IExplorerBrowser,
    action: &str,
    point: POINT,
) -> Result<()> {
    let shell: IShellView = browser.GetCurrentView()?;
    let view: IFolderView2 = shell.cast()?;
    let home = is_home(&view)?;
    if home && action == "sort" {
        return Err(Error::new(
            E_NOTIMPL,
            "Сортировка недоступна на главной странице.",
        ));
    }
    let selected;
    let action = if matches!(action, "new" | "more" | "view" | "sort") {
        let dark = crate::with(|a| a.dark).unwrap_or_else(|| crate::dark());
        let (style, rows) = match action {
            "sort" => return sort_menu(parent, &view, point, dark),
            "view" => (Style::View, view_rows(&view)?),
            "more" => (Style::More, more_rows(&shell, &view)?),
            _ => {
                if crate::context::new_menu(parent, &shell, point, dark)? {
                    return Ok(());
                }
                (
                    Style::New,
                    vec![
                        entry("mkdir", "Папку", "\u{e8b7}"),
                        entry("text", "Текстовый документ", "\u{e8a5}"),
                    ],
                )
            }
        };
        selected = popup::toolbar(parent, point, &rows, dark, style);
        let Some(id) = selected.as_deref() else {
            return Ok(());
        };
        id
    } else {
        action
    };
    if home && action == "filter" {
        let mut anchor = point;
        ScreenToClient(parent, &mut anchor);
        crate::home::menu(parent, anchor, "filter");
        return Ok(());
    }
    if home && (action.starts_with("mode:") || matches!(action, "checks" | "details" | "icons")) {
        return Err(Error::new(
            E_NOTIMPL,
            "Этот параметр вида недоступен на главной странице.",
        ));
    }
    if action == "options" {
        std::process::Command::new("control.exe")
            .arg("folders")
            .spawn()?;
        return Ok(());
    }
    if let Some(i) = action
        .strip_prefix("mode:")
        .and_then(|n| n.parse::<usize>().ok())
    {
        let (_, _, mode, size) = MODES[i];
        return view.SetViewModeAndIconSize(mode, size);
    }
    match action {
        "mkdir" | "text" => create(parent, &view, action == "mkdir"),
        "rename" => rename(parent, &view),
        "refresh" => shell.Refresh(),
        "selectall" | "invert" | "deselect" => {
            if crate::with(|a| {
                if !a.on_home() {
                    return false;
                }
                a.home_selection_command(action);
                true
            }) == Some(true)
            {
                return Ok(());
            }
            if action == "deselect" {
                view.SelectItem(-1, SVSI_DESELECTOTHERS.0 as u32)?;
                crate::with(|a| a.gallery_sync_selection());
                return Ok(());
            }
            let mut selected = std::collections::HashSet::new();
            if action == "invert" {
                let mut start = -1;
                for _ in 0..view.ItemCount(SVGIO_SELECTION)? {
                    start = view.GetSelectedItem(start)?;
                    selected.insert(start);
                }
            }
            for index in 0..view.ItemCount(SVGIO_ALLVIEW)? {
                view.SelectItem(
                    index,
                    if selected.contains(&index) {
                        SVSI_DESELECT
                    } else {
                        SVSI_SELECT
                    }
                    .0 as u32,
                )?;
            }
            crate::with(|a| a.gallery_sync_selection());
            Ok(())
        }
        "panel" | "preview" | "navigation" => {
            crate::with(|a| a.action(action, point));
            Ok(())
        }
        "checks" => {
            let mask = FWF_CHECKSELECT.0 as u32;
            view.SetCurrentFolderFlags(mask, view.GetCurrentFolderFlags()? ^ mask)
        }
        "zip" => crate::context::compress(&view.GetSelection(false)?, "zip", "zip"),
        "favorite" => crate::context::favorite(parent, &shell, point),
        "details" => view.SetViewModeAndIconSize(FVM_DETAILS, 16),
        "icons" => view.SetViewModeAndIconSize(FVM_ICON, 96),
        _ => {
            let verb = match action {
                "pin" => s!("pintohome"),
                "unpin" => s!("unpinfromhome"),
                "copy" => s!("copy"),
                "cut" => s!("cut"),
                "paste" => s!("paste"),
                "undo" => s!("undo"),
                "delete" => s!("delete"),
                "properties" => s!("properties"),
                "share" => s!("Windows.ModernShare"),
                "copypath" => s!("copyaspath"),
                _ => return Err(Error::from_hresult(E_INVALIDARG)),
            };
            invoke(parent, &shell, &view, action, verb)
        }
    }
}
