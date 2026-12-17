use super::*;
use windows::Win32::System::{Com::IDataObject, DataExchange::*, Memory::*};

pub(crate) unsafe fn copy_text(owner: HWND, path: &str) -> Result<()> {
    let text: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let data = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2)?;
    let ptr = GlobalLock(data).cast::<u16>();
    if ptr.is_null() {
        GlobalFree(Some(data));
        return Err(Error::from_win32());
    }
    std::ptr::copy_nonoverlapping(text.as_ptr(), ptr, text.len());
    GlobalUnlock(data);
    let result = OpenClipboard(Some(owner)).and_then(|_| {
        let result = EmptyClipboard()
            .and_then(|_| SetClipboardData(CF_UNICODETEXT.0 as _, Some(HANDLE(data.0))));
        CloseClipboard();
        result
    });
    if result.is_err() {
        GlobalFree(Some(data));
    }
    result.map(|_| ())
}
unsafe fn copy_folder(path: &str) -> Result<()> {
    let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
    let data: IDataObject = item.BindToHandler(None, &BHID_DataObject)?;
    OleSetClipboard(&data)?;
    OleFlushClipboard()
}
pub unsafe fn breadcrumb(
    h: HWND,
    p: POINT,
    id: &str,
    crumbs: &[(String, String)],
    dark: bool,
) -> Option<String> {
    let (kind, count) = id.split_once(':')?;
    let count = count.parse::<usize>().ok()?;
    let prefix = crumbs.get(..count)?;
    let entries = if kind == "ancestors" {
        prefix.iter().rev().cloned().collect::<Vec<_>>()
    } else {
        let root = prefix
            .last()
            .map_or("shell:Desktop", |(_, path)| path.as_str());
        location::subfolders(root)
    };
    let rows: Vec<_> = entries
        .into_iter()
        .map(|(title, path)| popup::Row {
            checked: false,
            disabled: false,
            id: path,
            title,
            image: Default::default(),
            icon: String::new(),
            hint: String::new(),
            submenu: false,
            children: Vec::new(),
        })
        .collect();
    popup::folders(h, p, &rows, dark)
}

pub unsafe fn address(h: HWND, p: POINT) -> bool {
    let mut local = p;
    ScreenToClient(h, &mut local);
    let Some((dark, path)) = with(|a| {
        let field = a.header_rect(201, 48, a.width - a.search_width() - 220, 32);
        inside(field, local).then(|| (a.dark, a.tab().path.clone()))
    })
    .flatten() else {
        return false;
    };
    let rows = [
        ("copy", "Копировать адрес", "\u{e8c8}"),
        ("text", "Копировать адрес как текст", "\u{e8c9}"),
        ("edit", "Изменить адрес", "\u{e70f}"),
        ("", "", ""),
        ("clear", "Удалить журнал", "\u{e74d}"),
    ]
    .map(|(id, title, icon)| popup::Row {
        checked: false,
        disabled: false,
        id: id.into(),
        title: title.into(),
        icon: icon.into(),
        hint: String::new(),
        submenu: false,
        image: Default::default(),
        children: Vec::new(),
    });
    if let Some(id) = popup::show(h, p, &rows, &[], dark) {
        let result = match id.as_str() {
            "copy" => copy_folder(&path).or_else(|_| copy_text(h, &path)),
            "text" => copy_text(h, &path),
            "edit" => {
                with(|a| a.start_edit(1));
                Ok(())
            }
            "clear" => {
                with(|a| {
                    for t in &mut a.tabs {
                        t.back.clear();
                        t.forward.clear();
                    }
                    a.redraw()
                });
                Ok(())
            }
            _ => Ok(()),
        };
        if let Err(e) = result {
            with(|a| a.error(&e.to_string()));
        }
    }
    true
}
// Shell can run its own message loop during a right-button drag.
unsafe extern "system" fn shell_menu(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(h, Some(shell_menu), id);
    }
    if msg == WM_CONTEXTMENU && l.0 != -1 && !down(VK_SHIFT) {
        let mut p = pt(l);
        let child = HWND(w.0 as _);
        ScreenToClient(child, &mut p);
        let event = MSG {
            hwnd: child,
            message: WM_RBUTTONUP,
            lParam: LPARAM(((p.y as u16 as usize) << 16 | p.x as u16 as usize) as isize),
            ..Default::default()
        };
        if route(&event) {
            return LRESULT(0);
        }
    }
    DefSubclassProc(h, msg, w, l)
}
pub unsafe fn route(m: &MSG) -> bool {
    let keyboard = m.message == WM_KEYDOWN
        && (m.wParam.0 == VK_APPS.0 as usize
            || (m.wParam.0 == VK_F10.0 as usize && down(VK_SHIFT)));
    if !keyboard && !matches!(m.message, WM_RBUTTONUP | WM_RBUTTONDOWN) {
        return false;
    }
    if down(VK_SHIFT) && !keyboard {
        return false;
    }
    crate::diagnostics::trace(format!(
        "Context input: message={} hwnd={:?} keyboard={keyboard}",
        m.message, m.hwnd
    ));
    if keyboard {
        let files = with(|a| {
            if a.editing != 0 || !a.on_files() || a.focus_area != FocusArea::Files || m.hwnd != a.h
            {
                return None;
            }
            let page = &a.tab().files.as_ref()?.page;
            let id = page
                .cursor
                .map(|i| format!("file:item:{i}"))
                .unwrap_or_else(|| "file:background".into());
            let body = a.body();
            let anchor = a.hits.iter().find(|(_, hit)| hit == &id).map_or(
                POINT {
                    x: body.left + a.px(40),
                    y: body.top + a.px(48),
                },
                |(r, _)| POINT {
                    x: r.left,
                    y: r.bottom,
                },
            );
            Some((a.h, anchor, id))
        })
        .flatten();
        if let Some((owner, anchor, id)) = files {
            files::menu(owner, anchor, &id);
            return true;
        }
        let gallery = with(|a| {
            if a.editing != 0
                || !a.on_gallery()
                || a.focus_area != FocusArea::Files
                || m.hwnd != a.h
            {
                return None;
            }
            let id = a
                .tab()
                .gallery
                .cursor
                .map(|i| format!("gallery:item:{i}"))
                .unwrap_or_else(|| "gallery:background".into());
            let body = a.body();
            let anchor = a.hits.iter().find(|(_, hit)| hit == &id).map_or(
                POINT {
                    x: body.left + a.px(40),
                    y: body.top + a.px(48),
                },
                |(r, _)| POINT {
                    x: r.left,
                    y: r.bottom,
                },
            );
            Some((a.h, anchor, id))
        })
        .flatten();
        if let Some((owner, anchor, id)) = gallery {
            gallery::menu(owner, anchor, &id);
            return true;
        }
        let home = with(|a| {
            if a.editing != 0 || !a.on_home() || a.focus_area != FocusArea::Files || m.hwnd != a.h {
                return None;
            }
            let item = a
                .tab()
                .view
                .inner
                .GetCurrentView::<IFolderView2>()
                .and_then(|view| view.GetSelection(false))
                .and_then(|items| items.GetItemAt(0))
                .ok();
            let path = item.as_ref().and_then(|item| {
                location::name(item, SIGDN_FILESYSPATH)
                    .or_else(|| location::name(item, SIGDN_DESKTOPABSOLUTEPARSING))
            });
            let id = path
                .and_then(|path| {
                    a.library
                        .entries
                        .iter()
                        .position(|e| e.path.eq_ignore_ascii_case(&path))
                })
                .map(|i| format!("home:item:{i}"))
                .unwrap_or_else(|| "home:background".into());
            let body = a.body();
            let anchor = a
                .hits
                .iter()
                .find(|(_, hit)| hit == &id)
                .map(|(r, _)| POINT {
                    x: r.left,
                    y: r.bottom,
                })
                .unwrap_or(POINT {
                    x: body.left + a.px(52),
                    y: body.top + a.px(48),
                });
            Some((a.h, anchor, id))
        })
        .flatten();
        if let Some((owner, anchor, id)) = home {
            // The popup owns a message loop, so release the App borrow first.
            home::menu(owner, anchor, &id);
            return true;
        }
    }
    let mut name = [0; 64];
    let n = GetClassNameW(m.hwnd, &mut name);
    if String::from_utf16_lossy(&name[..n as usize]) != "DirectUIHWND" && !keyboard {
        return false;
    }
    let Some((owner, inner, dark, search, selection, body)) = with(|a| {
        if a.editing != 0 || a.tabs.is_empty() || a.on_files() {
            return None;
        }
        let t = a.tab();
        let view = t
            .view
            .inner
            .GetCurrentView::<IShellView>()
            .ok()?
            .GetWindow()
            .ok()?;
        if view != m.hwnd && !IsChild(view, m.hwnd).as_bool() {
            return None;
        }
        Some((
            a.h,
            t.view.inner.clone(),
            a.dark,
            t.results.is_some(),
            t.view.counts().1 > 0,
            a.body(),
        ))
    })
    .flatten() else {
        return false;
    };
    let mut p = pt(m.lParam);
    if keyboard {
        p = POINT {
            x: body.left + 52,
            y: body.top + 48,
        };
        ClientToScreen(owner, &mut p);
    } else {
        ClientToScreen(m.hwnd, &mut p);
        let mut local = p;
        ScreenToClient(owner, &mut local);
        if !inside(body, local) {
            return false;
        }
        if inner
            .GetCurrentView::<IFolderView>()
            .and_then(|v| v.GetCurrentViewMode())
            .ok()
            == Some(FVM_DETAILS.0 as u32)
            && local.y < body.top + (26 * GetDpiForWindow(owner) / 96) as i32
        {
            return false;
        }
        if m.message == WM_RBUTTONDOWN {
            SetWindowSubclass(m.hwnd, Some(shell_menu), 101, 0);
            if let Ok(view) = inner
                .GetCurrentView::<IShellView>()
                .and_then(|v| v.GetWindow())
            {
                SetWindowSubclass(view, Some(shell_menu), 101, 0);
            }
            return false;
        }
        if GetCapture() == m.hwnd {
            ReleaseCapture();
        }
    }
    context::show(owner, &inner, p, selection, dark, search);
    true
}
