use super::*;
use std::cell::Cell;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
}

struct Active;
impl Drop for Active {
    fn drop(&mut self) {
        ACTIVE.with(|active| active.set(false));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Outcome {
    Editing,
    Commit,
    Cancel,
}

struct Editor {
    outcome: Cell<Outcome>,
}

unsafe extern "system" fn edit_proc(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    let editor = &*(data as *const Editor);
    match msg {
        WM_GETDLGCODE => return LRESULT((DLGC_WANTALLKEYS | DLGC_WANTCHARS) as isize),
        WM_KEYDOWN if w.0 == VK_RETURN.0 as usize || w.0 == VK_ESCAPE.0 as usize => {
            editor.outcome.set(if w.0 == VK_RETURN.0 as usize {
                Outcome::Commit
            } else {
                Outcome::Cancel
            });
            return LRESULT(0);
        }
        WM_CHAR if matches!(w.0, 13 | 27) => return LRESULT(0),
        WM_KILLFOCUS if editor.outcome.get() == Outcome::Editing => {
            editor.outcome.set(Outcome::Commit);
            let _ = PostMessageW(Some(h), WM_NULL, WPARAM(0), LPARAM(0));
        }
        WM_NCDESTROY => {
            editor.outcome.set(Outcome::Cancel);
            let _ = RemoveWindowSubclass(h, Some(edit_proc), data);
        }
        _ => {}
    }
    DefSubclassProc(h, msg, w, l)
}

struct Control {
    h: HWND,
    font: HFONT,
}
impl Drop for Control {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(Some(self.h)).as_bool() {
                let _ = DestroyWindow(self.h);
            }
            let _ = DeleteObject(self.font.into());
        }
    }
}

struct Placement {
    rect: RECT,
    font_size: i32,
    display: String,
    folder: bool,
    dark: bool,
}

struct Replay(Option<MSG>);
impl Drop for Replay {
    fn drop(&mut self) {
        if let Some(msg) = self.0 {
            unsafe {
                if IsWindow(Some(msg.hwnd)).as_bool() {
                    let _ = PostMessageW(Some(msg.hwnd), msg.message, msg.wParam, msg.lParam);
                }
            }
        }
    }
}

/// Scroll the selected row into view, then copy its name geometry. No App borrow
/// survives this function: creation, message dispatch and Shell UI can reenter.
unsafe fn placement(owner: HWND, path: &str) -> Result<Placement> {
    if let Some(Some(place)) = with(|a| {
        if a.h != owner || !a.on_files() {
            return None;
        }
        let (rect, display, folder) = a.files_rename_target(path)?;
        Some(Placement {
            rect,
            display,
            folder,
            font_size: a.px(12),
            dark: a.dark,
        })
    }) {
        let _ = UpdateWindow(owner);
        return Ok(place);
    }
    if let Some(Some(place)) = with(|a| {
        if a.h != owner || !a.on_gallery() {
            return None;
        }
        a.gallery_rename_target(path)
            .map(|(rect, display)| Placement {
                rect,
                display,
                font_size: a.px(12),
                folder: false,
                dark: a.dark,
            })
    }) {
        let _ = UpdateWindow(owner);
        return Ok(place);
    }
    let found = with(|a| {
        if a.h != owner || !a.on_home() {
            return false;
        }
        let page = &mut a.tabs[a.index].home;
        let Some((i, y)) = page
            .visible
            .iter()
            .find(|(i, _)| {
                a.library
                    .entries
                    .get(*i)
                    .is_some_and(|e| e.path.eq_ignore_ascii_case(path))
            })
            .copied()
        else {
            return false;
        };
        let row = if a.library.entries[i].folder {
            64.
        } else {
            46.
        };
        let height = (a.body().bottom - a.body().top) as f32 / a.scale;
        let page = &mut a.tabs[a.index].home;
        page.jump(page.scroll.min(y as f32).max(y as f32 + row - height));
        a.redraw();
        true
    }) == Some(true);
    if !found {
        return Err(Error::new(
            E_INVALIDARG,
            "Выбранный элемент не отображается на главной странице.",
        ));
    }
    // Redraw updates both clipping and hover actions before taking the snapshot.
    let _ = UpdateWindow(owner);
    with(|a| {
        if a.h != owner || !a.on_home() {
            return None;
        }
        let page = &a.tab().home;
        let (pos, &(i, y)) = page.visible.iter().enumerate().find(|(_, (i, _))| {
            a.library
                .entries
                .get(*i)
                .is_some_and(|e| e.path.eq_ignore_ascii_case(path))
        })?;
        let entry = &a.library.entries[i];
        let bounds = a.body();
        let width = ((bounds.right - bounds.left) as f32 / a.scale).round() as i32;
        let (x, name_y, name_width) = if entry.folder {
            ((pos % page.columns.max(1)) as i32 * 284 + 150, y + 8, 115)
        } else {
            let date = ((width * 3 + 494) / 7).max(282);
            let actions = a.hits.iter().any(|(_, id)| id == &format!("home:more:{i}"));
            (134, y + 7, date - 134 - if actions { 136 } else { 24 })
        };
        let px = |v: i32| (v as f32 * a.scale).round() as i32;
        let top = bounds.top + px(name_y - 3) - (page.scroll * a.scale).round() as i32;
        let rect = RECT {
            left: (bounds.left + px(x - 3)).max(bounds.left),
            top: top.max(bounds.top),
            right: (bounds.left + px(x + name_width + 3)).min(bounds.right - px(14)),
            bottom: (top + px(24)).min(bounds.bottom),
        };
        (rect.right > rect.left && rect.bottom > rect.top).then(|| Placement {
            rect,
            font_size: px(12).max(1),
            display: entry.name.clone(),
            folder: entry.folder,
            dark: a.dark,
        })
    })
    .flatten()
    .ok_or_else(|| Error::new(E_INVALIDARG, "Имя выбранного элемента не отображается."))
}

unsafe fn edit_name(
    owner: HWND,
    place: &Placement,
    name: &str,
    selection: usize,
) -> Result<(Option<String>, Replay)> {
    let state = Editor {
        outcome: Cell::new(Outcome::Editing),
    };
    let data = &state as *const Editor as usize;
    let r = place.rect;
    let h = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        w!("EDIT"),
        &HSTRING::from(name),
        WS_CHILD | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        Some(owner),
        None,
        None,
        None,
    )?;
    let control = Control {
        h,
        font: paint::font(place.font_size, false, false),
    };
    if !SetWindowSubclass(h, Some(edit_proc), data, data).as_bool() {
        return Err(Error::from_win32());
    }
    if place.dark {
        let _ = SetWindowTheme(h, w!("DarkMode_Explorer"), None);
    }
    SendMessageW(
        h,
        WM_SETFONT,
        Some(WPARAM(control.font.0 as usize)),
        Some(LPARAM(1)),
    );
    SendMessageW(h, EM_SETLIMITTEXT, Some(WPARAM(32767)), None);
    ShowWindow(h, SW_SHOW);
    SetFocus(Some(h));
    SendMessageW(
        h,
        EM_SETSEL,
        Some(WPARAM(0)),
        Some(LPARAM(selection as isize)),
    );

    let mut deferred = None;
    let mut msg = MSG::default();
    while state.outcome.get() == Outcome::Editing && IsWindow(Some(h)).as_bool() {
        match GetMessageW(&mut msg, None, 0, 0).0 {
            -1 => return Err(Error::from_win32()),
            0 => {
                PostQuitMessage(msg.wParam.0 as i32);
                state.outcome.set(Outcome::Cancel);
                break;
            }
            _ => {}
        }
        // An outside click commits first. Replay it after the editor and any
        // native rename UI close, so it cannot operate on the old selection.
        if msg.hwnd != h
            && matches!(
                msg.message,
                WM_LBUTTONDOWN
                    | WM_RBUTTONDOWN
                    | WM_MBUTTONDOWN
                    | WM_NCLBUTTONDOWN
                    | WM_NCRBUTTONDOWN
                    | WM_MOUSEWHEEL
                    | WM_MOUSEHWHEEL
            )
        {
            deferred = Some(msg);
            state.outcome.set(Outcome::Commit);
            break;
        }
        if msg.hwnd == owner && matches!(msg.message, WM_SIZE | WM_DPICHANGED | WM_CLOSE) {
            deferred = Some(msg);
            state.outcome.set(Outcome::Cancel);
            break;
        }
        // Sent focus notifications can end editing while GetMessage is running.
        if state.outcome.get() != Outcome::Editing {
            deferred = Some(msg);
            break;
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    let value = if state.outcome.get() == Outcome::Commit && IsWindow(Some(h)).as_bool() {
        let mut text = vec![0u16; GetWindowTextLengthW(h) as usize + 1];
        let len = GetWindowTextW(h, &mut text) as usize;
        Some(String::from_utf16_lossy(&text[..len]))
    } else {
        None
    };
    let restore_focus = GetFocus() == h;
    drop(control);
    if restore_focus && IsWindow(Some(owner)).as_bool() {
        SetFocus(Some(owner));
    }
    Ok((value, Replay(deferred)))
}

/// Call outside `with`: both the inline editor and IFileOperation pump messages.
pub(crate) unsafe fn rename(owner: HWND, view: &IFolderView2) -> Result<()> {
    if ACTIVE.with(|active| active.replace(true)) {
        return Ok(());
    }
    let _active = Active;
    let selected = view.GetSelection(false)?;
    let count = selected.GetCount()?;
    if count == 0 {
        return Err(Error::new(
            E_INVALIDARG,
            "Выберите один элемент для переименования.",
        ));
    }
    let selected_item = selected.GetItemAt(0)?;
    let item_path = |item: &IShellItem| {
        location::name(item, SIGDN_FILESYSPATH)
            .or_else(|| location::name(item, SIGDN_DESKTOPABSOLUTEPARSING))
    };
    let path = item_path(&selected_item)
        .ok_or_else(|| Error::new(E_INVALIDARG, "Не удалось определить выбранный элемент."))?;
    // Recent/Favorites may contain separate Shell rows for one filesystem item.
    // Treat them as one rename target, but never accept different selected files.
    for i in 1..count {
        if !item_path(&selected.GetItemAt(i)?)
            .is_some_and(|other| other.eq_ignore_ascii_case(&path))
        {
            return Err(Error::new(
                E_INVALIDARG,
                "Выберите один элемент для переименования.",
            ));
        }
    }
    rename_item(owner, &path, Some(view))
}

pub(crate) unsafe fn rename_path(owner: HWND, path: &str) -> Result<()> {
    if ACTIVE.with(|active| active.replace(true)) {
        return Ok(());
    }
    let _active = Active;
    rename_item(owner, path, None)
}

unsafe fn rename_item(owner: HWND, path: &str, view: Option<&IFolderView2>) -> Result<()> {
    // A Home row belongs to the virtual Home namespace even when it exposes a
    // filesystem path. Rename the actual item in its parent folder, not Home's
    // Recent/Favorites wrapper (which need not support filesystem operations).
    let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
    let place = placement(owner, &path)?;
    let original = if crate::files::supports(path) {
        // Filesystem tabs own their extension policy independently of Explorer.
        std::path::Path::new(path)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
    } else {
        location::name(&item, SIGDN_PARENTRELATIVEEDITING)
    }
    .unwrap_or_else(|| place.display.clone());
    // A hidden extension stays attached to the actual file. When it is visible,
    // select the stem only; folders (including dotted names) select everything.
    let filename = std::path::Path::new(&path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&original);
    let extension = if place.folder {
        None
    } else {
        filename
            .rsplit_once('.')
            .filter(|(stem, ext)| !stem.is_empty() && !ext.is_empty())
    };
    let hidden = extension.filter(|(stem, _)| place.display.eq_ignore_ascii_case(stem));
    let initial = if hidden.is_some() {
        place.display.as_str()
    } else {
        original.as_str()
    };
    let selection = if place.folder || hidden.is_some() {
        initial.encode_utf16().count()
    } else {
        initial
            .rsplit_once('.')
            .filter(|(stem, ext)| !stem.is_empty() && !ext.is_empty())
            .map_or_else(
                || initial.encode_utf16().count(),
                |(stem, _)| stem.encode_utf16().count(),
            )
    };
    // Keep replay alive across PerformOperations, which can itself pump messages.
    let (edited, _replay) = edit_name(owner, &place, initial, selection)?;
    let Some(edited) = edited else {
        return Ok(());
    };
    if edited == initial {
        return Ok(());
    }
    let name = if edited.is_empty() {
        // Let the Shell validate an empty name rather than accidentally turning
        // it into an extension-only filename when extensions are hidden.
        edited
    } else if let Some((_, ext)) = hidden {
        format!("{edited}.{ext}")
    } else {
        edited
    };
    if !place.folder && hidden.is_none() {
        if let Some((_, old_ext)) = extension {
            let new_ext = name.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
            if !old_ext.eq_ignore_ascii_case(new_ext)
                && MessageBoxW(Some(owner),
                    w!("После изменения расширения имени файла этот файл может оказаться недоступным.\nВы действительно хотите изменить расширение?"),
                    w!("Переименование"), MB_YESNO | MB_ICONEXCLAMATION | MB_DEFBUTTON2) != IDYES
            {
                return Ok(());
            }
        }
    }
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
    op.SetOwnerWindow(owner)?;
    // Keep error/conflict/permission UI enabled; the Shell owns validation and undo.
    op.SetOperationFlags(FOF_ALLOWUNDO | FOFX_ADDUNDORECORD)?;
    let tracker = view.is_none().then(crate::files::undo::tracker);
    op.RenameItem(&item, &HSTRING::from(&name), tracker.as_ref())?;
    op.PerformOperations()?;
    if op.GetAnyOperationsAborted()?.as_bool() {
        return Ok(());
    }
    if let Some(view) = view {
        let shell: IShellView = view.cast()?;
        let _ = shell.Refresh();
    }
    with(|a| {
        if a.on_files() {
            a.files_refresh();
        } else if a.on_gallery() {
            a.gallery_library.request(a.h, true);
        } else {
            a.library.request(a.h, a.scale);
        }
        a.redraw();
    });
    Ok(())
}
