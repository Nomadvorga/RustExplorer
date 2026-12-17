use super::*;

struct Tip {
    text: String,
    font: HFONT,
    dark: bool,
    padding: i32,
    window_owned: bool,
}

unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let create = &*(l.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(h, GWLP_USERDATA, create.lpCreateParams as isize);
    }
    let data = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Tip;
    match msg {
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT if !data.is_null() => {
            let tip = &*data;
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            let mut rect = RECT::default();
            GetClientRect(h, &mut rect);
            paint::fill(dc, rect, if tip.dark { 0x212121 } else { 0xc5c5c5 }, 0);
            InflateRect(&mut rect, -1, -1);
            paint::fill(dc, rect, if tip.dark { 0x2b2b2b } else { 0xf9f9f9 }, 0);
            rect.left += tip.padding - 1;
            rect.right -= tip.padding - 1;
            let old = SelectObject(dc, tip.font.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(if tip.dark { 0xffffff } else { 0x191919 }));
            DrawTextW(
                dc,
                &mut tip.text.encode_utf16().collect::<Vec<_>>(),
                &mut rect,
                DT_NOPREFIX | DT_SINGLELINE | DT_VCENTER,
            );
            SelectObject(dc, old);
            EndPaint(h, &ps);
            return LRESULT(0);
        }
        WM_NCDESTROY if !data.is_null() => {
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
            if (*data).window_owned {
                let tip = Box::from_raw(data);
                DeleteObject(tip.font.into());
            }
        }
        _ => {}
    }
    DefWindowProcW(h, msg, w, l)
}

pub unsafe fn show(owner: HWND, mut anchor: RECT, text: String, scale: f32, dark: bool) -> HWND {
    let class = w!("RustExplorerTooltip");
    let instance = GetModuleHandleW(None).unwrap_or_default();
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: instance.into(),
        lpszClassName: class,
        style: CS_DROPSHADOW,
        ..Default::default()
    });
    let px = |value: i32| (value as f32 * scale).round() as i32;
    let font = paint::font(px(12), false, false);
    let dc = GetDC(Some(owner));
    let old = SelectObject(dc, font.into());
    let mut size = SIZE::default();
    GetTextExtentPoint32W(dc, &text.encode_utf16().collect::<Vec<_>>(), &mut size);
    SelectObject(dc, old);
    ReleaseDC(Some(owner), dc);
    let width = size.cx + px(18);
    let height = px(31);
    let above = anchor.top >= px(44);
    let mut point = POINT {
        x: anchor.left,
        y: anchor.top,
    };
    ClientToScreen(owner, &mut point);
    anchor.right += point.x - anchor.left;
    anchor.bottom += point.y - anchor.top;
    anchor.left = point.x;
    anchor.top = point.y;
    let mut x = (anchor.left + anchor.right - width) / 2;
    let mut y = if above {
        anchor.top - height - px(4)
    } else {
        anchor.bottom + px(5)
    };
    let monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    if GetMonitorInfoW(monitor, &mut info).as_bool() {
        x = x.clamp(
            info.rcWork.left,
            (info.rcWork.right - width).max(info.rcWork.left),
        );
        if y < info.rcWork.top {
            y = anchor.bottom + px(5);
        }
        y = y.min(info.rcWork.bottom - height);
    }
    let data = Box::into_raw(Box::new(Tip {
        text,
        font,
        dark,
        padding: px(9),
        window_owned: false,
    }));
    let window = CreateWindowExW(
        WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT,
        class,
        &HSTRING::from(&(*data).text),
        WS_POPUP,
        x,
        y,
        width,
        height,
        Some(owner),
        None,
        Some(instance.into()),
        Some(data.cast()),
    );
    match window {
        Ok(h) => {
            // Before creation succeeds, the caller owns the allocation. A failed
            // CreateWindowEx can already have delivered WM_NCDESTROY.
            (*data).window_owned = true;
            let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, px(5), px(5));
            if SetWindowRgn(h, Some(region), false) == 0 {
                DeleteObject(region.into());
            }
            SetWindowPos(
                h,
                Some(HWND_TOPMOST),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            h
        }
        Err(_) => {
            let tip = Box::from_raw(data);
            DeleteObject(tip.font.into());
            HWND::default()
        }
    }
}
