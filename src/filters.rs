//! Column filter flyouts. Keep the Shell's list for input, accessibility and filtering.
use super::*;
use windows::Win32::UI::Accessibility::*;

pub struct Observer(HWINEVENTHOOK);

impl Drop for Observer {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                UnhookWinEvent(self.0);
            }
        }
    }
}

pub unsafe fn observe(frame: HWND) -> Observer {
    Observer(SetWinEventHook(
        EVENT_OBJECT_SHOW,
        EVENT_OBJECT_SHOW,
        None,
        Some(shown),
        std::process::id(),
        GetWindowThreadProcessId(frame, None),
        WINEVENT_OUTOFCONTEXT,
    ))
}

unsafe extern "system" fn shown(
    _: HWINEVENTHOOK,
    _: u32,
    h: HWND,
    object: i32,
    child: i32,
    thread: u32,
    _: u32,
) {
    if object != OBJID_WINDOW.0 || child != 0 || GetWindowThreadProcessId(h, None) != thread {
        return;
    }
    let mut class = [0u16; 32];
    let n = GetClassNameW(h, &mut class);
    if &class[..n as usize] != w!("DropDown").as_wide() {
        return;
    }
    let Ok(panel) = FindWindowExW(Some(h), None, w!("ListviewPopup"), None) else {
        return;
    };
    let mut previous = None;
    while let Ok(list) = FindWindowExW(Some(panel), previous, w!("SysListView32"), None) {
        previous = Some(list);
        if IsWindowVisible(list).as_bool() && SetWindowSubclass(list, Some(draw), 1, 0).as_bool() {
            InvalidateRect(Some(list), None, true);
        }
    }
}

unsafe extern "system" fn draw(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(h, Some(draw), id);
    } else if msg == WM_PAINT || msg == WM_PRINTCLIENT {
        let mut ps = PAINTSTRUCT::default();
        let dc = if msg == WM_PAINT {
            BeginPaint(h, &mut ps)
        } else {
            HDC(w.0 as _)
        };
        if !dc.is_invalid() && !paint_list(h, dc) {
            DefSubclassProc(
                h,
                WM_PRINTCLIENT,
                WPARAM(dc.0 as usize),
                LPARAM(PRF_CLIENT as isize),
            );
        }
        if msg == WM_PAINT {
            EndPaint(h, &ps);
        }
        return LRESULT(0);
    }
    DefSubclassProc(h, msg, w, l)
}

unsafe fn paint_list(list: HWND, target: HDC) -> bool {
    let mut client = RECT::default();
    if GetClientRect(list, &mut client).is_err() || client.right <= 0 || client.bottom <= 0 {
        return false;
    }
    let dc = CreateCompatibleDC(Some(target));
    let bitmap = CreateCompatibleBitmap(target, client.right, client.bottom);
    if dc.is_invalid() || bitmap.is_invalid() {
        DeleteDC(dc);
        DeleteObject(bitmap.into());
        return false;
    }
    let old = SelectObject(dc, bitmap.into());
    let font = SelectObject(
        dc,
        HFONT(SendMessageW(list, WM_GETFONT, None, None).0 as _).into(),
    );
    let brush = CreateSolidBrush(COLORREF(0xf9f9f9));
    FillRect(dc, &client, brush);
    DeleteObject(brush.into());
    let start = SendMessageW(list, LVM_GETTOPINDEX, None, None).0.max(0);
    let count = SendMessageW(list, LVM_GETITEMCOUNT, None, None).0;
    let visible = SendMessageW(list, LVM_GETCOUNTPERPAGE, None, None).0;
    let hover = SendMessageW(list, LVM_GETHOTITEM, None, None).0;
    let images = SHGetImageList::<IImageList>(SHIL_SMALL as i32).ok();
    let ok = (start..count.min(start + visible + 1))
        .all(|i| row(list, dc, i as usize, i == hover, images.as_ref()));
    if ok {
        BitBlt(
            target,
            0,
            0,
            client.right,
            client.bottom,
            Some(dc),
            0,
            0,
            SRCCOPY,
        );
    }
    SelectObject(dc, font);
    SelectObject(dc, old);
    DeleteObject(bitmap.into());
    DeleteDC(dc);
    ok
}

unsafe fn row(list: HWND, dc: HDC, index: usize, hot: bool, images: Option<&IImageList>) -> bool {
    let mut r = RECT::default();
    if SendMessageW(
        list,
        LVM_GETITEMRECT,
        Some(WPARAM(index)),
        Some(LPARAM((&mut r as *mut RECT) as isize)),
    )
    .0 == 0
    {
        return false;
    }
    let mut label = [0u16; 1024];
    let mut item = LVITEMW {
        mask: LVIF_TEXT | LVIF_STATE | LVIF_IMAGE,
        iItem: index as i32,
        stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_STATEIMAGEMASK.0 | LVIS_SELECTED.0),
        pszText: PWSTR(label.as_mut_ptr()),
        cchTextMax: label.len() as i32,
        ..Default::default()
    };
    if SendMessageW(
        list,
        LVM_GETITEMW,
        None,
        Some(LPARAM((&mut item as *mut LVITEMW) as isize)),
    )
    .0 == 0
        || item.pszText.0 != label.as_mut_ptr()
    {
        return false;
    }
    let check = HIMAGELIST(
        SendMessageW(
            list,
            LVM_GETIMAGELIST,
            Some(WPARAM(LVSIL_STATE as usize)),
            None,
        )
        .0,
    );
    let state = ((item.state.0 & LVIS_STATEIMAGEMASK.0) >> 12) as i32 - 1;
    let (mut cw, mut ch) = (0, 0);
    if state < 0
        || check.is_invalid()
        || !ImageList_GetIconSize(check, Some(&mut cw), Some(&mut ch)).as_bool()
    {
        return false;
    }
    let dpi = GetDpiForWindow(list) as i32;
    let px = |x: i32| (x * dpi + 48) / 96;
    let saved = SaveDC(dc);
    let mut area = RECT {
        left: r.left + px(32),
        right: r.right - px(2),
        ..r
    };
    if hot {
        paint::fill(dc, area, 0xd47800, px(3));
        let mut inner = area;
        InflateRect(&mut inner, -px(1), -px(1));
        paint::fill(dc, inner, 0xfae3c7, 0);
        for x in [area.left, area.right - 1] {
            for y in [area.top, area.bottom - 1] {
                SetPixelV(dc, x, y, COLORREF(0xf1dfc7));
            }
        }
    }
    let center = |size| r.top + (r.bottom - r.top - size) / 2;
    let theme = OpenThemeData(Some(list), w!("Button"));
    let x = r.left + px(8);
    let checkbox = RECT {
        left: x,
        top: center(ch),
        right: x + cw,
        bottom: center(ch) + ch,
    };
    if theme.is_invalid()
        || DrawThemeBackground(theme, dc, BP_CHECKBOX.0, 1 + 4 * state, &checkbox, None).is_err()
    {
        ImageList_Draw(check, state, dc, x, center(ch), ILD_TRANSPARENT);
    }
    if !theme.is_invalid() {
        CloseThemeData(theme);
    }
    if item.iImage >= 0 {
        let params = IMAGELISTDRAWPARAMS {
            cbSize: std::mem::size_of::<IMAGELISTDRAWPARAMS>() as u32,
            i: item.iImage,
            hdcDst: dc,
            x: r.left + px(38),
            y: center(px(16)),
            cx: px(16),
            cy: px(16),
            fStyle: ILD_TRANSPARENT.0,
            rgbBk: COLORREF(0xffffffff),
            ..Default::default()
        };
        if !images.is_some_and(|images| images.Draw(&params).is_ok()) {
            RestoreDC(dc, saved);
            return false;
        }
    }
    area.left = r.left + px(60);
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, COLORREF(0));
    let len = label.iter().position(|&c| c == 0).unwrap_or(label.len());
    DrawTextW(
        dc,
        &mut label[..len],
        &mut area,
        DT_NOPREFIX | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    RestoreDC(dc, saved);
    true
}
