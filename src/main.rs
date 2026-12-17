#![windows_subsystem = "windows"]
#![allow(unused_must_use)]
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let zero = LRESULT(0);
    if msg != 0 && msg == preferences::changed_message() {
        preferences::reload();
        return zero;
    }
    match msg {
        preferences::ASSOCIATIONS => {
            with(|a| a.pending_associations = true);
            PostMessageW(Some(h), files::model::READY, WPARAM(0), LPARAM(0));
            return zero;
        }
        WM_NCCALCSIZE if w.0 != 0 => {
            if IsZoomed(h).as_bool() {
                let r = &mut *(l.0 as *mut RECT);
                let border = GetSystemMetricsForDpi(SM_CXSIZEFRAME, GetDpiForWindow(h))
                    + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, GetDpiForWindow(h));
                InflateRect(r, -border, -border);
            }
            return zero;
        }
        WM_GETMINMAXINFO => {
            let info = &mut *(l.0 as *mut MINMAXINFO);
            let dpi = GetDpiForWindow(h) as i32;
            info.ptMinTrackSize = POINT {
                x: 700 * dpi / 96,
                y: 360 * dpi / 96,
            };
            return zero;
        }
        WM_NCHITTEST => {
            let mut p = pt(l);
            ScreenToClient(h, &mut p);
            if let Some(code) = with(|a| {
                let b = a.px(6);
                let x = p.x;
                let y = p.y;
                let right = x >= a.px(a.width) - b;
                let bottom = y >= a.px(a.height) - b;
                if !IsZoomed(h).as_bool() {
                    match (x < b, right, y < b, bottom) {
                        (true, _, true, _) => return HTTOPLEFT,
                        (_, true, true, _) => return HTTOPRIGHT,
                        (true, _, _, true) => return HTBOTTOMLEFT,
                        (_, true, _, true) => return HTBOTTOMRIGHT,
                        (true, _, _, _) => return HTLEFT,
                        (_, true, _, _) => return HTRIGHT,
                        (_, _, true, _) => return HTTOP,
                        (_, _, _, true) => return HTBOTTOM,
                        _ => {}
                    }
                }
                if y < a.header_y(40) && a.hit(p).is_empty() {
                    HTCAPTION
                } else {
                    HTCLIENT
                }
            }) {
                return LRESULT(code as isize);
            }
        }
        WM_CONTEXTMENU if w.0 == h.0 as usize && menus::address(h, pt(l)) => return zero,
        WM_CHAR => {
            if with(|a| {
                if !a.on_files()
                    || a.editing != 0
                    || a.focus_area != FocusArea::Files
                    || down(VK_CONTROL)
                    || down(VK_MENU)
                {
                    return false;
                }
                let Some(letter) = char::from_u32(w.0 as u32) else {
                    return false;
                };
                let files = a.tabs[a.index].files.as_mut().unwrap();
                if !files.page.type_select(letter, &files.model.entries) {
                    return false;
                }
                files.cancel_selection_restore();
                a.tick();
                InvalidateRect(Some(h), Some(&a.body()), false);
                true
            }) == Some(true)
            {
                return zero;
            }
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_GETOBJECT => {
            if let Some(result) = home::accessibility::get_object(h, w, l) {
                return result;
            }
        }
        WM_MOVE => {
            with(|a| a.hide_tip());
            // Moving a window need not repaint it, but UIA bounds are in screen pixels.
            home::accessibility::refresh(h);
        }
        WM_PAINT => {
            if with(|a| {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                a.paint(dc, ps.rcPaint);
                EndPaint(h, &ps);
            })
            .is_some()
            {
                // UIA notifications can reenter; painting must release App first.
                home::accessibility::refresh(h);
                return zero;
            }
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            if let Some(b) = with(|a| {
                let dc = HDC(w.0 as _);
                SetTextColor(dc, COLORREF(if a.dark { 0xffffff } else { 0 }));
                SetBkColor(dc, COLORREF(if a.dark { 0x222222 } else { 0xffffff }));
                a.brush
            }) {
                return LRESULT(b.0 as _);
            }
        }
        WM_DPICHANGED => {
            let r = *(l.0 as *const RECT);
            SetWindowPos(
                h,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER,
            );
            with(|a| a.layout());
            return zero;
        }
        WM_SIZE if w.0 == SIZE_MINIMIZED as usize => {
            with(|a| {
                a.hide_tip();
                a.buffer = paint::Buffer::default();
                a.files_pause();
            });
            return zero;
        }
        WM_SIZE => {
            with(|a| a.layout());
            return zero;
        }
        WM_SETTINGCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED => {
            with(|a| {
                if msg == WM_SETTINGCHANGE {
                    for tab in &mut a.tabs {
                        if let Some(files) = &mut tab.files {
                            files.page.invalidate_fonts();
                        }
                    }
                }
                a.theme();
            });
        }
        WM_FONTCHANGE => {
            with(|a| {
                for tab in &mut a.tabs {
                    if let Some(files) = &mut tab.files {
                        files.page.invalidate_fonts();
                    }
                }
                a.redraw();
            });
        }
        WM_ACTIVATE => {
            let active = w.0 & 0xffff != WA_INACTIVE as usize;
            if active {
                preferences::reload();
            }
            if with(|a| a.activate(active)).is_none() {
                // Modal Shell calls can synchronously change activation during a borrow.
                PostMessageW(Some(h), SYNC_ACTIVATION, WPARAM(0), LPARAM(0));
            }
        }
        SYNC_ACTIVATION => {
            with(|a| a.activate(GetActiveWindow() == h));
            return zero;
        }
        home::READY => {
            with(|a| {
                let changed = a.library.receive();
                if changed && a.on_home() {
                    a.redraw();
                }
            });
            return zero;
        }
        gallery::READY => {
            with(|a| {
                let revision = a.gallery_library.revision;
                let changed = a.gallery_library.receive();
                if changed && a.on_gallery() {
                    a.gallery_redraw_frame();
                    if revision != a.gallery_library.revision {
                        a.redraw();
                    }
                }
            });
            return zero;
        }
        files::model::READY => {
            with(|a| a.files_pump());
            return zero;
        }
        files::COMMAND => {
            files::dispatch(h);
            return zero;
        }
        WM_APP_FILES_MEDIA => {
            with(|a| {
                if a.on_files() {
                    InvalidateRect(Some(h), Some(&a.body()), false);
                }
            });
            return zero;
        }
        observe::CHANGED => {
            SetTimer(Some(h), 4, 20, None);
            return zero;
        }
        WM_TIMER => {
            with(|a| {
                if w.0 == 3 {
                    a.files_pump();
                } else if w.0 == 12 {
                    a.files_auto_scroll();
                } else if w.0 == 9 {
                    a.gallery_frame();
                } else if w.0 == 8 {
                    a.home_frame();
                } else if w.0 == 7 {
                    if a.activation.finished() {
                        KillTimer(Some(h), 7);
                    }
                    a.redraw_title();
                } else if w.0 == 6 {
                    if a.fades.values().all(|f| f.finished()) {
                        KillTimer(Some(h), 6);
                        a.fades.clear();
                    }
                    let bar = a.header_rect(0, 89, a.width, 46);
                    InvalidateRect(Some(h), Some(&bar), false);
                } else if w.0 == 5 {
                    KillTimer(Some(h), 5);
                    a.show_tip();
                } else if w.0 == 4 {
                    KillTimer(Some(h), 4);
                    a.tick();
                } else if w.0 == 2 {
                    if MOTION.with(|m| m.borrow().1.elapsed().as_millis() > 160) {
                        KillTimer(Some(h), 2);
                    }
                    a.redraw();
                } else {
                    if IsIconic(h).as_bool() {
                        return;
                    }
                    if a.editing != 0 && GetFocus() != a.edit && GetForegroundWindow() == a.h {
                        a.end_edit();
                    }
                    a.tick();
                }
            });
            return zero;
        }
        WM_MOUSEMOVE => {
            let mut transfer = None;
            with(|a| {
                let p = pt(l);
                if a.on_files() && a.files_resize(p) {
                    return;
                }
                if a.on_files() && a.tabs[a.index].files.as_mut().unwrap().page.drag(p) {
                    InvalidateRect(Some(h), Some(&a.body()), false);
                    return;
                }
                if a.on_files() {
                    if let Some((paths, right)) = a.files_move(p) {
                        if !paths.is_empty() {
                            transfer = Some((paths, p, right));
                        }
                        return;
                    }
                }
                if a.on_gallery() && a.tabs[a.index].gallery.drag(p) {
                    InvalidateRect(Some(h), Some(&a.body()), false);
                    return;
                }
                if (a.on_home() && a.tabs[a.index].home.drag(p)) || a.side.drag_scroll(p) {
                    a.redraw();
                    return;
                }
                let on = a.side.on_bar(p);
                if on != a.side.expanded {
                    a.side.expanded = on;
                    animate(h, if on { "expand" } else { "shrink" }.into());
                }
                a.track_tip(p);
                if a.drag {
                    a.side_width = ((p.x as f32 / a.scale) as i32).clamp(130, 450);
                    a.layout();
                    return;
                }
                let hit = a.hit(p);
                let previous_mouse = a.mouse;
                let old_hit = a.hit(a.mouse);
                let body = a.body();
                let home_hover = |point: POINT| {
                    (
                        inside(body, point),
                        inside(body, point) && point.x >= body.right - a.px(12),
                    )
                };
                let hover_changed = hit != old_hit
                    || a.side.hover_key(p) != a.side.hover_key(a.mouse)
                    || a.side.on_bar(p) != a.side.on_bar(a.mouse)
                    || (a.on_home() && home_hover(p) != home_hover(a.mouse));
                a.fade_toolbar(p);
                if hit != old_hit
                    && !hit.is_empty()
                    && !hit.starts_with("home:")
                    && !hit.starts_with("gallery:")
                    && !hit.starts_with("file:")
                    && hit != "search"
                    && !(a.header_y(89)..a.header_y(135)).contains(&p.y)
                {
                    animate(h, hit);
                }
                a.mouse = p;
                if a.side_visible
                    && (p.x - a.px(a.side_width)).abs() < a.px(4)
                    && p.y > a.header_y(136)
                {
                    SetCursor(LoadCursorW(None, IDC_SIZEWE).ok());
                } else if a.on_files()
                    && a.tabs
                        .get(a.index)
                        .and_then(|tab| tab.files.as_ref())
                        .and_then(|files| files.page.details_resize_hit(p))
                        .is_some()
                {
                    SetCursor(LoadCursorW(None, IDC_SIZEWE).ok());
                }
                let mut t = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                    dwFlags: TME_LEAVE,
                    hwndTrack: h,
                    ..Default::default()
                };
                TrackMouseEvent(&mut t);
                if hover_changed {
                    a.redraw_hover(previous_mouse);
                }
            });
            if let Some((paths, point, right)) = transfer {
                with(|a| a.files_freeze_layout(true));
                ReleaseCapture();
                // DoDragDrop pumps messages and must run after releasing App.
                let result = drag_drop::begin(h, &paths, point, right);
                with(|a| a.files_freeze_layout(false));
                if let Err(error) = result {
                    diagnostics::trace(format!("Files: drag failed: {error}"));
                    with(|a| a.error(&error.to_string()));
                }
            }
            return zero;
        }
        0x02a3 => {
            with(|a| {
                let old = a.mouse;
                a.fade_toolbar(POINT { x: -1, y: -1 });
                a.mouse = POINT { x: -1, y: -1 };
                a.hide_tip();
                if a.side.expanded {
                    a.side.expanded = false;
                    animate(h, "shrink".into());
                }
                a.redraw_hover(old);
            });
            return zero;
        }
        WM_MOUSEWHEEL => {
            let mut p = pt(l);
            ScreenToClient(h, &mut p);
            if with(|a| {
                if inside(a.side_rect(), p) {
                    a.hide_tip();
                    a.side.wheel((w.0 >> 16) as i16 as i32);
                    a.redraw();
                    true
                } else if a.on_home() && inside(a.body(), p) {
                    a.wheel_home((w.0 >> 16) as i16 as i32);
                    true
                } else if a.on_gallery() && inside(a.body(), p) {
                    a.gallery_wheel((w.0 >> 16) as i16 as i32, w.0 & 8 != 0);
                    true
                } else if a.on_files() && inside(a.body(), p) {
                    a.files_wheel((w.0 >> 16) as i16 as i32, w.0 & 8 != 0);
                    true
                } else {
                    false
                }
            }) == Some(true)
            {
                return zero;
            }
        }
        WM_XBUTTONDOWN | WM_XBUTTONDBLCLK => return LRESULT(1),
        WM_XBUTTONUP | WM_APPCOMMAND if matches!(mouse_command(msg, w, l), 1 | 2) => {
            with(|a| {
                a.action(
                    if mouse_command(msg, w, l) == 1 {
                        "back"
                    } else {
                        "forward"
                    },
                    POINT::default(),
                )
            });
            return LRESULT(1);
        }
        WM_RBUTTONDOWN => {
            if with(|a| {
                if !a.on_files() {
                    return false;
                }
                a.end_edit();
                a.hide_tip();
                a.files_press_right(pt(l))
            }) == Some(true)
            {
                return zero;
            }
        }
        WM_RBUTTONUP => {
            let p = pt(l);
            let gesture = with(|a| a.on_files() && a.files_release(p)) == Some(true);
            if gesture {
                ReleaseCapture();
            }
            if let Some(Some(id)) =
                with(|a| (a.on_files() && inside(a.body(), p)).then(|| a.hit(p)))
            {
                files::menu(h, p, &id);
                return zero;
            }
            if gesture {
                return zero;
            }
            if let Some(Some(id)) =
                with(|a| (a.on_gallery() && inside(a.body(), p)).then(|| a.hit(p)))
            {
                gallery::menu(h, p, &id);
                return zero;
            }
            if let Some(Some(id)) = with(|a| (a.on_home() && inside(a.body(), p)).then(|| a.hit(p)))
            {
                home::menu(h, p, &id);
                return zero;
            }
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            with(|a| {
                let p = pt(l);
                a.end_edit();
                a.hide_tip();
                if a.files_begin_resize(pt(l)) {
                    return;
                }
                if a.on_files() && a.tabs[a.index].files.as_mut().unwrap().page.begin_drag(p) {
                    a.pressed = "scroll".into();
                    SetCapture(h);
                    return;
                }
                if msg == WM_LBUTTONDBLCLK && a.on_files() && inside(a.body(), p) {
                    if let Some(index) = a
                        .hit(p)
                        .strip_prefix("file:item:")
                        .and_then(|s| s.parse().ok())
                    {
                        let checkbox = a
                            .tab()
                            .files
                            .as_ref()
                            .is_some_and(|f| f.page.checkbox_hit(index, p));
                        if checkbox {
                            a.files_press(p, w.0 & 8 != 0, w.0 & 4 != 0);
                        } else {
                            a.files_open(index, false);
                        }
                    }
                    return;
                }
                if a.files_press(p, w.0 & 8 != 0, w.0 & 4 != 0) {
                    return;
                }
                if a.gallery_press(p) {
                    a.pressed = "scroll".into();
                    return;
                }
                if msg == WM_LBUTTONDBLCLK && a.on_gallery() && inside(a.body(), p) {
                    let id = a.hit(p);
                    a.gallery_open(&id);
                    return;
                }
                if a.home_press(p) {
                    a.pressed = "scroll".into();
                    return;
                }
                if msg == WM_LBUTTONDBLCLK && a.on_home() && inside(a.body(), p) {
                    let id = a.hit(p);
                    a.home_open(&id, false);
                    return;
                }
                if a.side_visible && p.x < a.px(a.side_width - 2) && a.side.begin_scroll(p) {
                    a.pressed = "scroll".into();
                    SetCapture(h);
                    a.redraw();
                    return;
                }
                a.pressed = a.hit(p);
                a.drag = a.side_visible
                    && (p.x - a.px(a.side_width)).abs() < a.px(4)
                    && p.y > a.header_y(136);
                SetCapture(h);
                a.redraw();
            });
            return zero;
        }
        WM_CAPTURECHANGED => {
            with(|a| {
                a.drag = false;
                a.side.end_scroll();
                if a.on_home() {
                    a.tabs[a.index].home.release();
                }
                if a.on_gallery() {
                    a.tabs[a.index].gallery.release();
                }
                if a.on_files() {
                    a.files_end_resize();
                    a.tabs[a.index].files.as_mut().unwrap().page.release();
                    a.files_cancel_gesture();
                }
                a.pressed.clear();
            });
        }
        WM_LBUTTONUP | WM_MBUTTONUP => {
            let mut breadcrumb = None;
            let mut command = None;
            let mut home_menu = None;
            with(|a| {
                let mut p = pt(l);
                let id = a.hit(p);
                let pressed = std::mem::take(&mut a.pressed);
                let file_gesture = msg == WM_LBUTTONUP && a.on_files() && a.files_release(p);
                let file_resize = msg == WM_LBUTTONUP
                    && pressed == "file:resize"
                    && a.on_files()
                    && a.files_end_resize();
                ReleaseCapture();
                if file_gesture || file_resize {
                    return;
                }
                a.side.end_scroll();
                if a.on_home() {
                    a.tabs[a.index].home.release();
                }
                if a.on_gallery() {
                    a.tabs[a.index].gallery.release();
                }
                if a.on_files() {
                    a.tabs[a.index].files.as_mut().unwrap().page.release();
                    PostMessageW(Some(h), files::model::READY, WPARAM(0), LPARAM(0));
                }
                if pressed == "scroll" {
                    a.redraw();
                    return;
                }
                if std::mem::take(&mut a.drag) {
                    return;
                }
                if msg == WM_MBUTTONUP {
                    if a.on_files() && id.starts_with("file:item:") {
                        if let Some(index) =
                            id.strip_prefix("file:item:").and_then(|s| s.parse().ok())
                        {
                            a.files_open(index, true);
                        }
                    } else if a.on_home() && id.starts_with("home:item:") {
                        a.home_open(&id, true);
                    } else if let Some(i) = id.strip_prefix('#').and_then(|s| s.parse().ok()) {
                        a.close(i);
                    } else if let Some(path) = id.strip_prefix('@') {
                        a.add(path.into());
                    } else if inside(a.side_rect(), p) {
                        if let Some(path) = a.side.click(p) {
                            a.add(path);
                        }
                    }
                    return;
                }
                if inside(a.side_rect(), p) {
                    if let Some(path) = a.side.click(p) {
                        a.go(path, 0);
                    }
                    a.redraw();
                } else if id == pressed {
                    if let Some((r, _)) = a.hits.iter().find(|(_, v)| *v == id) {
                        p = POINT {
                            x: if id == "filter" {
                                (r.left + r.right) / 2
                            } else {
                                r.left
                            },
                            y: r.bottom,
                        };
                    }
                    if a.on_home() && (id == "filter" || id.starts_with("home:more:")) {
                        home_menu = Some((p, id));
                    } else if a.on_home() && id.starts_with("home:") {
                        a.home_action(&id);
                    } else if a.on_gallery() && id.starts_with("gallery:") {
                        a.gallery_action(&id);
                    } else if a.on_files() && id.starts_with("file:") {
                        a.files_action(&id);
                    } else if id.starts_with("folders:") || id.starts_with("ancestors:") {
                        a.open_crumb = id.clone();
                        ClientToScreen(h, &mut p);
                        breadcrumb = Some((id, p, a.tab().crumbs.clone(), a.dark));
                    } else if id == "new" && !a.tab().can_create() {
                        return;
                    } else if matches!(id.as_str(), "new" | "sort" | "view" | "more" | "rename")
                        || (a.on_gallery()
                            && matches!(id.as_str(), "cut" | "copy" | "delete" | "share"))
                    {
                        ClientToScreen(h, &mut p);
                        command =
                            Some((id, p, (!a.on_files()).then(|| a.tab().view.inner.clone())));
                    } else {
                        a.action(&id, p);
                    }
                    a.redraw();
                }
            });
            // The popup runs a message loop. Release the App borrow before opening it.
            if let Some((p, id)) = home_menu {
                home::menu(h, p, &id);
            }
            if let Some((id, p, crumbs, dark)) = breadcrumb {
                let path = menus::breadcrumb(h, p, &id, &crumbs, dark);
                with(|a| {
                    a.open_crumb.clear();
                    a.redraw_title();
                    if let Some(path) = path {
                        a.go(path, 0);
                    }
                });
            }
            if let Some((id, p, browser)) = command {
                let result = if let Some(browser) = browser {
                    commands::run(h, &browser, &id, p)
                } else {
                    files::command(h, &id, p)
                };
                with(|a| {
                    if let Err(e) = result {
                        if e.code().0 as u32 != 0x800704c7 {
                            a.error(&e.to_string());
                        }
                    }
                    if !a.tabs.is_empty() {
                        a.gallery_sync_selection();
                        a.tick();
                        a.redraw();
                    }
                });
            }
            return zero;
        }
        WM_CLOSE => {
            home::accessibility::retire();
            if with(|a| {
                a.hide_tip();
                for t in a.tabs.drain(..) {
                    t.view.destroy();
                }
                DeleteObject(a.font.into());
                DeleteObject(a.brush.into());
            })
            .is_some()
            {
                DestroyWindow(h);
            }
            return zero;
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            return zero;
        }
        _ => {}
    }
    DefWindowProcW(h, msg, w, l)
}
unsafe fn launch() -> Result<()> {
    let (options_store, settings) = preferences::initialize()?;
    if let Ok(theme) = LoadLibraryW(w!("uxtheme.dll")) {
        if let Some(mode) = GetProcAddress(theme, PCSTR(135 as _)) {
            let prefer: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(mode);
            prefer(1);
        }
    }
    let instance = HINSTANCE(GetModuleHandleW(None)?.0);
    let icon = LoadIconW(Some(instance), PCWSTR(1 as _))?;
    let class = w!("RustExplorerFrame");
    RegisterClassW(&WNDCLASSW {
        style: CS_DBLCLKS,
        hInstance: instance,
        hIcon: icon,
        hCursor: LoadCursorW(None, IDC_ARROW)?,
        lpfnWndProc: Some(proc),
        lpszClassName: class,
        ..Default::default()
    });
    let dpi = GetDpiForSystem() as i32;
    let h = CreateWindowExW(
        WS_EX_APPWINDOW,
        class,
        w!("RustExplorer"),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        902 * dpi / 96,
        543 * dpi / 96,
        None,
        None,
        Some(instance),
        None,
    )?;
    SetWindowPos(
        h,
        None,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
    )?;
    let edit = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("EDIT"),
        None,
        WS_CHILD | WINDOW_STYLE(ES_AUTOHSCROLL as _),
        0,
        0,
        0,
        0,
        Some(h),
        None,
        Some(instance),
        None,
    )?;
    SetWindowSubclass(edit, Some(paint::edit_proc), 1, 0);
    let font = paint::font(14 * dpi / 96, false, false);
    SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), None);
    let mut a = App {
        options_store,
        settings,
        pending_options: None,
        pending_associations: false,
        h,
        edit,
        font,
        editing: 0,
        focus_area: FocusArea::Files,
        labels: labels::Renderer::new().ok(),
        tabs: vec![],
        index: 0,
        closed: vec![],
        side: sidebar::Sidebar::with_settings(settings),
        side_refresh: None,
        library: Default::default(),
        gallery_library: Default::default(),
        preview: preview::Preview::new(),
        buffer: paint::Buffer::default(),
        panel: 0,
        scale: 1.,
        dark: true,
        accent: 0xffc24c,
        width: 902,
        height: 543,
        mouse: POINT { x: -1, y: -1 },
        hits: vec![],
        counts: (0, 0),
        details_mode: true,
        can_share: false,
        selected_size: String::new(),
        selection_stamp: None,
        side_width: 194,
        side_visible: true,
        drag: false,
        pressed: String::new(),
        open_crumb: String::new(),
        fades: Default::default(),
        activation: Fade::constant(0.),
        maximized: false,
        icon,
        brush: HBRUSH::default(),
        tip: HWND::default(),
        tip_target: None,
        tips: vec![],
    };
    a.theme();
    a.layout();
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| settings.startup_path().to_owned());
    a.add(
        if std::path::Path::new(&path).is_absolute() && !path.contains('%') {
            path
        } else {
            location::resolve(
                &path,
                &std::env::current_dir()
                    .unwrap_or_default()
                    .to_string_lossy(),
            )
            .unwrap_or(path)
        },
    )?;
    APP.with(|cell| *cell.borrow_mut() = Some(a));
    SetTimer(Some(h), 1, 250, None);
    let (sender, snapshots) = std::sync::mpsc::sync_channel(1);
    let (stop, shutdown) = std::sync::mpsc::channel::<Option<Vec<(String, i32)>>>();
    with(|a| a.side_refresh = Some(stop.clone()));
    let target = h.0 as usize;
    std::thread::spawn(move || {
        if OleInitialize(None).is_err() {
            return;
        }
        let mut expanded: Option<Vec<(String, i32)>> = None;
        loop {
            let mut snapshot = sidebar::Sidebar::new(preferences::snapshot());
            if let Some(paths) = expanded.take() {
                snapshot.rebuild_expanded(&paths);
            }
            if sender.send(snapshot).is_err() {
                break;
            }
            if PostMessageW(Some(HWND(target as _)), WM_APP + 41, WPARAM(0), LPARAM(0)).is_err() {
                break;
            }
            match shutdown.recv_timeout(std::time::Duration::from_secs(5)) {
                Ok(Some(paths)) => expanded = Some(paths),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                _ => break,
            }
        }
        OleUninitialize();
    });
    SetTimer(Some(h), 4, 20, None);
    let _filters = filters::observe(h);
    let _selection_events = observe::start(h);
    let _file_drop = drag_drop::Registration::new(h, files::drop_folder)?;
    let _association_events = preferences::observe_associations(h);
    ShowWindow(h, SW_SHOW);
    // Shell can activate the host before App is installed. Synchronize the
    // initial title state after showing it as well as on later WM_ACTIVATE.
    with(|a| a.activate(GetForegroundWindow() == h));
    UpdateWindow(h);
    let mut m = MSG::default();
    let mut wheel = scroll::Wheel::default();
    while GetMessageW(&mut m, None, 0, 0).0 > 0 {
        if m.hwnd == h && m.message == WM_TIMER && m.wParam.0 == 10 {
            wheel.flush(h);
            continue;
        }
        if m.message == WM_MOUSEWHEEL
            && m.wParam.0 & 0x0c == 0
            && IsChild(h, m.hwnd).as_bool()
            && wheel.accept(h, &m)
        {
            continue;
        }
        if matches!(
            m.message,
            WM_KEYDOWN | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_CLOSE
        ) {
            wheel.flush(h);
        }
        if m.message == browser::NAVIGATION_CHANGED && m.hwnd == h {
            wheel.cancel(h);
            with(|a| a.tick());
            continue;
        }
        if m.message == WM_APP + 41 && m.hwnd == h {
            if let Ok(snapshot) = snapshots.try_recv() {
                with(|a| {
                    if a.on_home() {
                        a.library.request(h, a.scale);
                    }
                    if a.side.refresh(snapshot) {
                        a.redraw();
                    }
                });
            }
            continue;
        }
        if matches!(
            m.message,
            WM_XBUTTONDOWN | WM_XBUTTONUP | WM_XBUTTONDBLCLK | WM_APPCOMMAND
        ) && IsChild(h, m.hwnd).as_bool()
            && matches!(mouse_command(m.message, m.wParam, m.lParam), 1 | 2)
        {
            SendMessageW(h, m.message, Some(m.wParam), Some(m.lParam));
            continue;
        }
        if m.message == WM_MOUSEWHEEL
            && m.wParam.0 & 8 != 0
            && (m.hwnd == h || IsChild(h, m.hwnd).as_bool())
        {
            let mut pos = pt(m.lParam);
            ScreenToClient(h, &mut pos);
            if with(|a| {
                if !inside(a.body(), pos) {
                    return false;
                }
                if a.on_gallery() {
                    a.gallery_wheel((m.wParam.0 >> 16) as i16 as i32, true);
                    true
                } else if a.on_files() {
                    a.files_wheel((m.wParam.0 >> 16) as i16 as i32, true);
                    true
                } else {
                    a.on_home() || a.tab().view.zoom((m.wParam.0 >> 16) as i16).is_ok()
                }
            }) == Some(true)
            {
                continue;
            }
        }
        if matches!(m.message, WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_RBUTTONDOWN)
            && (m.hwnd == h || IsChild(h, m.hwnd).as_bool())
        {
            with(|a| {
                if a.focus_area != FocusArea::Files {
                    a.focus_area = FocusArea::Files;
                    if GetFocus() == h && !a.tab().custom_view() {
                        a.tab().view.focus();
                    }
                    a.redraw();
                }
            });
        }
        if menus::route(&m) {
            continue;
        }
        if m.message == WM_KEYDOWN || m.message == WM_SYSKEYDOWN {
            let command = with(|a| {
                if (!a.on_gallery() && !a.on_files())
                    || a.editing != 0
                    || a.focus_area != FocusArea::Files
                {
                    return None;
                }
                let k = VIRTUAL_KEY(m.wParam.0 as u16);
                let action = match (down(VK_CONTROL), down(VK_MENU), k) {
                    (true, false, VK_C) if down(VK_SHIFT) => "copypath",
                    (true, false, VK_C) => "copy",
                    (true, false, VK_X) => "cut",
                    (true, false, VK_V) if a.on_files() => "paste",
                    (true, false, VK_Z) if a.on_files() => "undo",
                    (false, false, VK_DELETE) => "delete",
                    (false, true, VK_RETURN) => "properties",
                    _ => return None,
                };
                Some(((!a.on_files()).then(|| a.tab().view.inner.clone()), action))
            })
            .flatten();
            if let Some((browser, action)) = command {
                let result = if let Some(browser) = browser {
                    commands::run(h, &browser, action, POINT::default())
                } else {
                    files::command(h, action, POINT::default())
                };
                with(|a| {
                    if let Err(error) = result {
                        if error.code().0 as u32 != 0x800704c7 {
                            a.error(&error.to_string());
                        }
                    }
                    a.gallery_sync_selection();
                    if action == "delete" {
                        a.gallery_library.request(h, true);
                    }
                    a.tick();
                    a.redraw();
                });
                continue;
            }
        }
        if m.message == WM_KEYDOWN
            && m.wParam.0 == VK_F2.0 as usize
            && !down(VK_CONTROL)
            && !down(VK_MENU)
        {
            let rename = with(|a| {
                (a.tab().custom_view() && a.editing == 0 && a.focus_area == FocusArea::Files)
                    .then(|| (a.h, (!a.on_files()).then(|| a.tab().view.inner.clone())))
            })
            .flatten();
            if let Some((owner, browser)) = rename {
                let result = if let Some(browser) = browser {
                    commands::run(owner, &browser, "rename", POINT::default())
                } else {
                    files::command(owner, "rename", POINT::default())
                };
                with(|a| {
                    if let Err(error) = result {
                        a.error(&error.to_string());
                    }
                    a.tick();
                    a.redraw();
                });
                continue;
            }
        }
        // Read selection after the Shell has dispatched the input. Coalesce key repeats
        // and multiple clicks without waiting for the periodic folder refresh.
        if matches!(m.message, WM_LBUTTONUP | WM_KEYUP) && IsChild(h, m.hwnd).as_bool() {
            SetTimer(Some(h), 4, 20, None);
        }
        if (WM_KEYFIRST..=WM_KEYLAST).contains(&m.message) && with(|a| a.key(&m)) == Some(true) {
            continue;
        }
        TranslateMessage(&m);
        DispatchMessageW(&m);
    }
    let _ = stop.send(None);
    APP.with(|a| a.take());
    Ok(())
}
fn main() {
    std::panic::set_hook(Box::new(|e| {
        let _ = std::fs::write(
            std::env::temp_dir().join("RustExplorer-panic.log"),
            format!("{e}"),
        );
    }));
    unsafe {
        if OleInitialize(None).is_ok() {
            if let Err(e) = launch() {
                MessageBoxW(
                    None,
                    &HSTRING::from(e.to_string()),
                    w!("RustExplorer"),
                    MB_ICONERROR,
                );
            }
            OleUninitialize();
        }
    }
}
mod browser;
mod commands;
mod context;
mod diagnostics;
mod drag_drop;
mod files;
mod filters;
mod find;
mod focus;
mod folder_view;
mod gallery;
mod home;
use focus::FocusArea;
mod labels;
mod location;
mod menus;
mod observe;
mod options;
mod paint;
mod popup;
mod preferences;
mod preview;
mod scroll;
mod sidebar;
mod tooltip;
use browser::Host as Browser;
use std::cell::RefCell;
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{LibraryLoader::*, Ole::*, Registry::*},
        UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};
const PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
const HOME: &str = "::{F874310E-B6B7-47DC-BC84-B9E6B38F5903}";
const SYNC_ACTIVATION: u32 = WM_APP + 43;
const WM_APP_FILES_MEDIA: u32 = WM_APP + 49;
struct Tab {
    home: home::Page,
    gallery: gallery::Page,
    files: Option<files::State>,
    view: Browser,
    path: String,
    parent: Option<String>,
    title: String,
    crumbs: Vec<(String, String)>,
    image: sidebar::Icon,
    back: Vec<String>,
    forward: Vec<String>,
    pending: Option<i32>,
    queued: std::collections::VecDeque<i32>,
    query: String,
    scope: String,
    results: Option<find::Search>,
}
struct App {
    options_store: options::Store,
    settings: options::Settings,
    pending_options: Option<options::Settings>,
    pending_associations: bool,
    library: home::Library,
    gallery_library: gallery::Library,
    h: HWND,
    edit: HWND,
    font: HFONT,
    editing: u8,
    focus_area: FocusArea,
    labels: Option<labels::Renderer>,
    tabs: Vec<Tab>,
    index: usize,
    closed: Vec<String>,
    side: sidebar::Sidebar,
    side_refresh: Option<std::sync::mpsc::Sender<Option<Vec<(String, i32)>>>>,
    preview: preview::Preview,
    buffer: paint::Buffer,
    panel: u8,
    scale: f32,
    dark: bool,
    accent: u32,
    width: i32,
    height: i32,
    mouse: POINT,
    hits: Vec<(RECT, String)>,
    counts: (i32, i32),
    details_mode: bool,
    can_share: bool,
    selected_size: String,
    selection_stamp: Option<(String, std::time::Instant)>,
    side_width: i32,
    side_visible: bool,
    drag: bool,
    pressed: String,
    open_crumb: String,
    fades: std::collections::HashMap<String, Fade>,
    activation: Fade,
    maximized: bool,
    icon: HICON,
    brush: HBRUSH,
    tip: HWND,
    tip_target: Option<RECT>,
    tips: Vec<(RECT, String)>,
}
thread_local! {static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
thread_local! {static MOTION:RefCell<(String,std::time::Instant,bool)>=RefCell::new((String::new(),std::time::Instant::now(),false));}
fn mouse_command(msg: u32, w: WPARAM, l: LPARAM) -> usize {
    if msg == WM_APPCOMMAND {
        (l.0 as usize >> 16) & 0xfff
    } else {
        (w.0 >> 16) & 0xffff
    }
}
impl Tab {
    fn can_create(&self) -> bool {
        // Wait for the Shell to resolve aliases and commit the destination.
        self.pending.is_none()
            && self.results.is_none()
            && (self.files.is_some()
                || (!self.path.eq_ignore_ascii_case(PC) && !self.custom_view()))
    }

    fn commit(&mut self, path: String, dir: i32) {
        if self.path == path {
            return;
        }
        self.parent = location::parent(&path);
        let previous = std::mem::replace(&mut self.path, path);
        match dir {
            -1 => {
                self.back.pop();
                self.forward.push(previous);
            }
            1 => {
                self.forward.pop();
                self.back.push(previous);
            }
            2 => {} // Initial resolution of a Shell alias.
            _ => {
                self.back.push(previous);
                self.forward.clear();
            }
        }
    }
}
#[derive(Clone, Copy)]
enum Transition {
    Activation,
    Toolbar,
}

impl Transition {
    fn seconds(self) -> f32 {
        match self {
            Self::Activation => 0.267,
            Self::Toolbar => 0.083,
        }
    }
}
struct Fade {
    transition: Transition,
    start: std::time::Instant,
    from: f32,
    to: f32,
}
impl Fade {
    fn constant(value: f32) -> Self {
        Self {
            transition: Transition::Activation,
            start: std::time::Instant::now(),
            from: value,
            to: value,
        }
    }
    fn finished(&self) -> bool {
        self.from == self.to || self.start.elapsed().as_secs_f32() >= self.transition.seconds()
    }
    fn value(&self) -> f32 {
        let t = (self.start.elapsed().as_secs_f32() / self.transition.seconds()).min(1.);
        let progress = match self.transition {
            Transition::Activation => t,
            Transition::Toolbar => t * t * (3. - 2. * t),
        };
        self.from + (self.to - self.from) * progress
    }
}
unsafe fn animations_enabled() -> bool {
    let mut enable = BOOL(0);
    SystemParametersInfoW(
        SPI_GETCLIENTAREAANIMATION,
        0,
        Some((&mut enable as *mut BOOL).cast()),
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
    );
    enable.as_bool()
}
unsafe fn animate(h: HWND, id: String) {
    if animations_enabled() {
        MOTION.with(|m| *m.borrow_mut() = (id, std::time::Instant::now(), true));
        SetTimer(Some(h), 2, 15, None);
    }
}
fn fraction(id: &str) -> f32 {
    MOTION.with(|m| {
        let state = m.borrow();
        if !state.2 || state.0 != id {
            1.
        } else {
            1. - (1. - (state.1.elapsed().as_secs_f32() / 0.16).min(1.)).powi(3)
        }
    })
}
fn with<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(f))
}
fn pt(l: LPARAM) -> POINT {
    POINT {
        x: l.0 as i16 as i32,
        y: (l.0 >> 16) as i16 as i32,
    }
}
fn inside(r: RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
unsafe fn dark() -> bool {
    let mut light = 1u32;
    RegGetValueW(
        HKEY_CURRENT_USER,
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
        w!("AppsUseLightTheme"),
        RRF_RT_REG_DWORD,
        None,
        Some((&mut light as *mut u32).cast()),
        Some(&mut 4),
    );
    light == 0
}
unsafe fn system_accent(dark: bool) -> u32 {
    let mut palette = [0u32; 8];
    let mut bytes = std::mem::size_of_val(&palette) as u32;
    let status = RegGetValueW(
        HKEY_CURRENT_USER,
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent"),
        w!("AccentPalette"),
        RRF_RT_REG_BINARY,
        None,
        Some(palette.as_mut_ptr().cast()),
        Some(&mut bytes),
    );
    if status.is_ok() && bytes >= 20 {
        palette[if dark { 1 } else { 4 }] & 0xffffff
    } else if dark {
        0xffc24c
    } else {
        0xc06700
    }
}
unsafe fn down(k: VIRTUAL_KEY) -> bool {
    GetKeyState(k.0 as i32) < 0
}
impl App {
    unsafe fn hide_tip(&mut self) {
        KillTimer(Some(self.h), 5);
        self.tip_target = None;
        if !self.tip.is_invalid() {
            DestroyWindow(self.tip);
            self.tip = HWND::default();
        }
    }
    unsafe fn track_tip(&mut self, p: POINT) {
        let target = self
            .tips
            .iter()
            .rev()
            .find(|(rect, _)| inside(*rect, p))
            .map(|(rect, _)| *rect);
        // Hover belongs to a command, so pointer jitter within that command
        // must not restart the delay or destroy its already visible tooltip.
        if target.is_some() && target == self.tip_target {
            return;
        }
        if p == self.mouse && target.is_none() && self.tip_target.is_none() {
            return;
        }
        self.hide_tip();
        if self.editing != 0 || !self.pressed.is_empty() {
            return;
        }
        self.tip_target = target;
        if target.is_some() || inside(self.side_rect(), p) {
            SetTimer(Some(self.h), 5, 500, None);
        }
    }
    unsafe fn show_tip(&mut self) {
        if self.editing != 0 || !self.pressed.is_empty() || GetForegroundWindow() != self.h {
            return;
        }
        if let Some((rect, text)) = self.tips.iter().rev().find(|(r, _)| inside(*r, self.mouse)) {
            self.tip = tooltip::show(self.h, *rect, text.clone(), self.scale, self.dark);
            return;
        }
        if !inside(self.side_rect(), self.mouse) {
            return;
        }
        let Some((r, name)) = &self.side.tip else {
            return;
        };
        let mut p = POINT {
            x: r.left - self.px(5),
            y: r.top + self.px(3),
        };
        ClientToScreen(self.h, &mut p);
        let dc = GetDC(Some(self.h));
        let f = paint::font(self.px(12), false, false);
        let old = SelectObject(dc, f.into());
        let mut size = SIZE::default();
        GetTextExtentPoint32W(dc, &name.encode_utf16().collect::<Vec<_>>(), &mut size);
        SelectObject(dc, old);
        ReleaseDC(Some(self.h), dc);
        DeleteObject(f.into());
        if let Ok(h) = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT,
            w!("STATIC"),
            &HSTRING::from(name),
            WS_POPUP | WS_BORDER | WINDOW_STYLE(0x201),
            p.x,
            p.y,
            size.cx + self.px(12),
            self.px(26),
            Some(self.h),
            None,
            None,
            None,
        ) {
            self.tip = h;
            SendMessageW(h, WM_SETFONT, Some(WPARAM(self.font.0 as _)), None);
            ShowWindow(h, SW_SHOWNOACTIVATE);
        }
    }
    fn px(&self, v: i32) -> i32 {
        (v as f32 * self.scale).round() as i32
    }
    fn rect(&self, x: i32, y: i32, w: i32, h: i32) -> RECT {
        RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        }
    }
    // Only the restored window reserves the top eight DIPs above the tabs.
    fn header_offset(&self) -> i32 {
        if self.maximized {
            8
        } else {
            0
        }
    }
    fn header_y(&self, y: i32) -> i32 {
        self.px(y - self.header_offset())
    }
    fn header_rect(&self, x: i32, y: i32, w: i32, h: i32) -> RECT {
        self.rect(x, y - self.header_offset(), w, h)
    }
    fn content_rect(&self, x: i32, width: i32) -> RECT {
        let top = 136 - self.header_offset();
        self.rect(x, top, width, self.height - top - 24)
    }
    fn side_rect(&self) -> RECT {
        self.content_rect(
            0,
            if self.side_visible {
                self.side_width
            } else {
                0
            },
        )
    }
    fn body(&self) -> RECT {
        let s = if self.side_visible {
            self.side_width + 3
        } else {
            0
        };
        self.content_rect(s, self.width - s - if self.panel > 0 { 290 } else { 0 })
    }
    fn tab(&self) -> &Tab {
        &self.tabs[self.index]
    }
    fn hit(&self, p: POINT) -> String {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| inside(*r, p))
            .map(|i| i.1.clone())
            .unwrap_or_default()
    }
    unsafe fn redraw(&self) {
        InvalidateRect(Some(self.h), None, false);
    }
    unsafe fn redraw_hover(&self, previous: POINT) {
        let body = self.body();
        if self.on_home() && inside(body, previous) != inside(body, self.mouse) {
            let bar = RECT {
                left: body.right - self.px(12),
                ..body
            };
            InvalidateRect(Some(self.h), Some(&bar), false);
        }
        for point in [previous, self.mouse] {
            let region = if point.y < self.header_y(136) {
                self.rect(0, 0, self.width, 136 - self.header_offset())
            } else if inside(self.side_rect(), point) {
                self.side_rect()
            } else if (self.on_home() || self.on_files()) && inside(self.body(), point) {
                let body = self.body();
                if point.x >= body.right - self.px(12) {
                    RECT {
                        left: body.right - self.px(12),
                        ..body
                    }
                } else if let Some((rect, _)) = self.hits.iter().rev().find(|(rect, id)| {
                    (id.starts_with("home:") || id.starts_with("file:"))
                        && id != "home:background"
                        && id != "file:background"
                        && inside(*rect, point)
                }) {
                    *rect
                } else {
                    continue;
                }
            } else if point.y >= self.px(self.height - 24) {
                self.rect(0, self.height - 24, self.width, 24)
            } else {
                continue;
            };
            InvalidateRect(Some(self.h), Some(&region), false);
        }
    }
    unsafe fn redraw_title(&self) {
        let r = self.rect(0, 0, self.width, 88 - self.header_offset());
        InvalidateRect(Some(self.h), Some(&r), false);
    }
    unsafe fn activate(&mut self, active: bool) {
        if !active {
            self.hide_tip();
        }
        let to = if active { 1. } else { 0. };
        if self.activation.to == to {
            return;
        }
        let from = self.activation.value();
        self.activation = Fade::constant(to);
        if from != to && animations_enabled() && SetTimer(Some(self.h), 7, 15, None) != 0 {
            self.activation.from = from;
        } else {
            KillTimer(Some(self.h), 7);
        }
        self.redraw_title();
    }
    unsafe fn fade_toolbar(&mut self, p: POINT) {
        let target = |point: POINT| {
            if (self.header_y(89)..self.header_y(135)).contains(&point.y) {
                self.hit(point)
            } else {
                String::new()
            }
        };
        let old = target(self.mouse);
        let new = target(p);
        if old == new || !animations_enabled() {
            return;
        }
        for (id, to) in [(old, 0.), (new, 1.)] {
            if id.is_empty() {
                continue;
            }
            let from = self.fades.get(&id).map_or(1. - to, Fade::value);
            self.fades.insert(
                id,
                Fade {
                    transition: Transition::Toolbar,
                    start: std::time::Instant::now(),
                    from,
                    to,
                },
            );
        }
        SetTimer(Some(self.h), 6, 15, None);
    }
    unsafe fn layout(&mut self) {
        self.hide_tip();
        let mut r = RECT::default();
        GetClientRect(self.h, &mut r);
        self.scale = GetDpiForWindow(self.h) as f32 / 96.;
        self.maximized = IsZoomed(self.h).as_bool();
        self.width = (r.right as f32 / self.scale).round() as i32;
        self.height = (r.bottom as f32 / self.scale).round() as i32;
        self.side_width = self.side_width.min(self.width - 510).max(130);
        if !self.tabs.is_empty() {
            self.tab().view.resize(self.body());
        }
        if self.editing > 0 {
            self.position_edit();
        }
        self.redraw();
    }
    unsafe fn theme(&mut self) {
        self.hide_tip();
        self.dark = dark();
        self.accent = system_accent(self.dark);
        let flag = self.dark as i32;
        DwmSetWindowAttribute(
            self.h,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&flag as *const i32).cast(),
            4,
        );
        if !self.brush.is_invalid() {
            DeleteObject(self.brush.into());
        }
        self.brush = CreateSolidBrush(COLORREF(if self.dark { 0x222222 } else { 0xffffff }));
        self.redraw();
    }
    unsafe fn add(&mut self, path: String) -> Result<()> {
        let view = Browser::new(self.h, self.body())?;
        let mut dest = path;
        let search_parts = location::search_parts(&dest);
        let native = files::supports(&dest) || search_parts.is_some();
        let (results, scope, query, title, crumbs, pending) =
            if let Some((query, scope)) = search_parts {
                let results = find::Search::start(&scope, &query, self.settings);
                let title = format!("Результаты поиска — {query}");
                let crumbs = vec![(title.clone(), dest.clone())];
                (Some(results), scope, query, title, crumbs, None)
            } else if native {
                let title = files::title(&dest);
                let crumbs = files::crumbs(&dest);
                (None, String::new(), String::new(), title, crumbs, None)
            } else {
                if let Err(e) = view.navigate(&dest) {
                    if dest != HOME {
                        self.error(&format!("Не удалось открыть {dest}\n{e}"));
                    }
                    dest = PC.into();
                    view.navigate(PC)?;
                }
                (
                    None,
                    String::new(),
                    String::new(),
                    "Загрузка…".into(),
                    vec![],
                    Some(2),
                )
            };
        if !self.tabs.is_empty() {
            self.files_pause();
            self.tab().view.show(false);
        }
        self.index = self.tabs.len();
        let file_state = native.then(|| {
            files::State::new(
                std::path::PathBuf::from(if results.is_some() { &scope } else { &dest }),
                self.h,
                results.is_some(),
                self.settings,
            )
        });
        self.tabs.push(Tab {
            home: Default::default(),
            gallery: Default::default(),
            files: file_state,
            view,
            parent: location::parent(&dest),
            path: dest,
            title,
            crumbs,
            image: sidebar::Icon(HICON::default()),
            back: vec![],
            forward: vec![],
            pending,
            queued: Default::default(),
            query,
            scope,
            results,
        });
        if self.tabs.last().is_some_and(|t| t.results.is_some()) {
            SetTimer(Some(self.h), 3, 16, None);
        }
        if self.tabs.len() == 1 {
            self.tab().present(self.h);
            if self.on_home() {
                self.library.request(self.h, self.scale);
            }
            if self.on_gallery() {
                self.tabs[self.index].gallery.restore_zoom();
                self.gallery_library.request(self.h, false);
            }
        } else {
            self.switch(self.index);
        }
        self.caption();
        Ok(())
    }
    unsafe fn switch(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if self.index != i {
            home::accessibility::retire();
            self.files_pause();
        }
        self.focus_area = FocusArea::Files;
        self.end_edit();
        if self.index != i {
            self.tab().view.show(false);
        }
        self.index = i;
        self.tab().view.resize(self.body());
        self.tab().present(self.h);
        if self.on_home() {
            self.library.request(self.h, self.scale);
        }
        if self.on_gallery() {
            self.tabs[self.index].gallery.restore_zoom();
            self.gallery_library.request(self.h, false);
        }
        self.tick();
        self.caption();
        self.redraw();
    }
    unsafe fn caption(&self) {
        let tab = self.tab();
        let title = if location::is_known_user_folder(&tab.path) {
            location::display_name(&tab.path).unwrap_or_else(|| tab.title.clone())
        } else if self.settings.enabled(options::Key::FullPathTitle) && files::supports(&tab.path) {
            tab.path.clone()
        } else {
            tab.title.clone()
        };
        SetWindowTextW(self.h, &HSTRING::from(format!("{title} — RustExplorer")));
    }
    unsafe fn close(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if i == self.index {
            home::accessibility::retire();
        }
        if self.tabs.len() == 1 {
            PostMessageW(Some(self.h), WM_CLOSE, WPARAM(0), LPARAM(0));
            return;
        }
        let t = self.tabs.remove(i);
        self.closed.push(t.path);
        t.view.destroy();
        if i < self.index || self.index == self.tabs.len() {
            self.index -= 1;
        }
        self.switch(self.index);
    }
    unsafe fn tick(&mut self) {
        if self.tabs.is_empty() {
            return;
        }
        // Shell events handle selection promptly; the slower fallback also
        // observes providers that do not emit accessibility notifications.
        SetTimer(
            Some(self.h),
            1,
            if self.panel != 0 { 250 } else { 1000 },
            None,
        );
        if self.on_files() {
            debug_assert!(
                !self.tab().view.initialized(),
                "filesystem rendering cannot retain a Shell view"
            );
            let files = self.tabs[self.index].files.as_ref().unwrap();
            let counts = (
                files.model.entries.len() as i32,
                files.page.selected.len() as i32,
            );
            let paths = if self.panel != 0 {
                files.paths()
            } else {
                Vec::new()
            };
            let label = files
                .page
                .selected
                .first()
                .and_then(|i| files.model.entries.get(*i))
                .map(|e| e.label.clone())
                .unwrap_or_default();
            let can_share = !files.page.selected.is_empty()
                && files
                    .page
                    .selected
                    .iter()
                    .all(|i| files.model.entries.get(*i).is_some_and(|e| !e.is_dir));
            let size = if counts.1 == 1 && can_share {
                files
                    .page
                    .selected
                    .first()
                    .and_then(|i| files.model.entries.get(*i))
                    .map(|e| format!("{} байт", e.size))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let mode = files.page.mode == 4;
            let changed = self.counts != counts
                || self.can_share != can_share
                || self.selected_size != size
                || self.details_mode != mode;
            self.counts = counts;
            self.can_share = can_share;
            self.selected_size = size;
            self.details_mode = mode;
            let preview_changed =
                self.panel != 0 && self.preview.update_paths(&paths, &label, self.panel == 2);
            if changed || preview_changed {
                self.redraw();
            }
            self.run_history();
            return;
        }
        // A virtual namespace may activate a filesystem folder through Shell.
        // Transfer that navigation to our model and release the Shell host.
        if let Some((path, _)) = self.tab().view.current() {
            if files::supports(&path) {
                let direction = self.tabs[self.index].pending.take().unwrap_or(0);
                self.go(path, direction);
                return;
            }
        }
        let t = &mut self.tabs[self.index];
        let mut change = false;
        if t.results.as_ref().is_some_and(find::Search::is_pending) {
            SetTimer(Some(self.h), 3, 16, None);
        } else {
            KillTimer(Some(self.h), 3);
        }
        if t.view.navigation() == browser::Navigation::Failed {
            t.pending = None;
            t.queued.clear();
        }
        if let Some((p, n)) = t.results.is_none().then(|| t.view.current()).flatten() {
            if !p.is_empty() && (p != t.path || n != t.title || t.pending.is_some()) {
                if p.eq_ignore_ascii_case(PC) && !t.view.has_saved_view() {
                    if let Ok(view) = t.view.inner.GetCurrentView::<IFolderView2>() {
                        let _ = view.SetViewModeAndIconSize(FVM_TILE, 48);
                    }
                }
                let dir = t.pending.take().unwrap_or(0);
                let was_custom = t.custom_view();
                t.commit(p, dir);
                if t.custom_view() || was_custom {
                    // Navigation can finish after focus has moved to the editor or chrome.
                    if self.editing == 0 && self.focus_area.in_view() {
                        t.present(self.h);
                    } else {
                        t.view.show(!t.custom_view());
                    }
                }
                if t.is_home() {
                    self.library.request(self.h, self.scale);
                }
                if t.is_gallery() {
                    t.gallery.restore_zoom();
                    self.gallery_library.request(self.h, false);
                }
                t.query.clear();
                t.title = n;
                t.crumbs = location::crumbs(&t.path, &t.title);
                t.image = sidebar::small_icon(&t.path);
                change = true;
            }
        }
        let counts = t.view.counts();
        if t.is_gallery() {
            self.gallery_library.request(self.h, false);
        }
        if t.is_home() {
            t.sync_selection();
        }
        let selection = (counts.1 > 0)
            .then(|| {
                t.view
                    .inner
                    .GetCurrentView::<IShellView>()
                    .and_then(|v| v.GetItemObject::<IShellItemArray>(SVGIO_SELECTION))
                    .ok()
            })
            .flatten();
        let can_share = selection.as_ref().is_some_and(|items| {
            items
                .GetAttributes(
                    SIATTRIBFLAGS_OR,
                    windows::Win32::System::SystemServices::SFGAO_FOLDER,
                )
                .is_ok_and(|flags| flags.0 == 0)
        });
        let size = if can_share && counts.1 == 1 {
            let item = selection.and_then(|items| items.GetItemAt(0).ok());
            let identity = item
                .as_ref()
                .and_then(|item| location::name(item, SIGDN_DESKTOPABSOLUTEPARSING));
            if identity.as_ref().is_some_and(|key| {
                self.selection_stamp
                    .as_ref()
                    .is_some_and(|(old, at)| old == key && at.elapsed().as_secs() < 2)
            }) {
                self.selected_size.clone()
            } else {
                self.selection_stamp = identity.map(|key| (key, std::time::Instant::now()));
                item.and_then(|item| item.cast::<IShellItem2>().ok())
                    .and_then(|item| preview::property(&item, w!("System.Size")))
                    .unwrap_or_default()
            }
        } else {
            self.selection_stamp = None;
            String::new()
        };
        change |= size != self.selected_size;
        self.selected_size = size;
        change |= self.can_share != can_share;
        self.can_share = can_share;
        if let Ok(mode) = t
            .view
            .inner
            .GetCurrentView::<IFolderView>()
            .and_then(|v| v.GetCurrentViewMode())
        {
            let details = mode == FVM_DETAILS.0 as u32;
            change |= self.details_mode != details;
            self.details_mode = details;
        }
        if self.panel != 0 && self.preview.update(&t.view.inner, self.panel == 2) {
            change = true;
        }
        if change {
            self.caption();
        }
        if change || self.counts != counts {
            self.counts = counts;
            self.redraw();
        }
        self.run_history();
    }
    unsafe fn error(&self, text: &str) {
        MessageBoxW(
            Some(self.h),
            &HSTRING::from(text),
            w!("Проводник"),
            MB_ICONERROR,
        );
    }
    unsafe fn go(&mut self, p: String, dir: i32) {
        if p.is_empty() {
            return;
        }
        let t = &mut self.tabs[self.index];
        if p == t.path && dir != 2 {
            return;
        }
        home::accessibility::retire();
        if dir == 0 {
            t.queued.clear();
        }
        if files::supports(&p) || location::search_parts(&p).is_some() {
            let parts = location::search_parts(&p);
            let root = parts
                .as_ref()
                .map(|(_, scope)| scope.as_str())
                .unwrap_or(&p);
            t.view.unload();
            t.files = Some(files::State::new(
                std::path::PathBuf::from(root),
                self.h,
                parts.is_some(),
                self.settings,
            ));
            if let Some((query, scope)) = parts {
                t.results = Some(find::Search::start(&scope, &query, self.settings));
                t.title = format!("Результаты поиска — {query}");
                t.crumbs = vec![(t.title.clone(), p.clone())];
                t.scope = scope;
                t.query = query;
                SetTimer(Some(self.h), 3, 16, None);
            } else {
                t.results = None;
                t.query.clear();
                t.scope.clear();
                t.title = files::title(&p);
                t.crumbs = files::crumbs(&p);
            }
            t.pending = None;
            t.commit(p, dir);
            self.focus_area = FocusArea::Files;
            SetFocus(Some(self.h));
            self.tick();
            self.caption();
            self.redraw();
            return;
        }
        t.files = None;
        if let Err(e) = t.view.navigate(&p) {
            self.error(&format!("Не удалось открыть {p}\n{e}"));
            return;
        } else {
            t.results = None;
            t.query.clear();
            t.pending = Some(dir);
        }
        self.focus_area = FocusArea::Files;
        if !t.custom_view() {
            t.view.focus();
        }
        self.caption();
        self.redraw();
    }
    unsafe fn run_history(&mut self) {
        loop {
            let t = &mut self.tabs[self.index];
            if t.pending.is_some() || t.view.navigation() == browser::Navigation::Pending {
                return;
            }
            let Some(dir) = t.queued.pop_front() else {
                return;
            };
            if let Some(path) = if dir < 0 {
                t.back.last()
            } else {
                t.forward.last()
            } {
                let target = path.clone();
                self.go(target, dir);
            }
        }
    }
    fn search_width(&self) -> i32 {
        // Allocate 30% after excluding the fixed navigation controls and margins.
        (((self.width - 256) * 3) / 10).max(130)
    }
    unsafe fn position_edit(&self) {
        let s = self.search_width();
        let (x, w) = if self.editing == 1 {
            (211, self.width - s - 239)
        } else {
            (self.width - s, s - 56)
        };
        SetWindowPos(
            self.edit,
            Some(HWND_TOP),
            self.px(x),
            self.header_y(54),
            self.px(w),
            self.px(23),
            SWP_SHOWWINDOW,
        );
    }
    unsafe fn start_edit(&mut self, kind: u8) {
        self.focus_area = FocusArea::Tabs;
        self.editing = kind;
        let t = self.tab();
        let value = if kind == 1 { &t.path } else { &t.query };
        SetWindowTextW(self.edit, &HSTRING::from(value));
        self.position_edit();
        SetFocus(Some(self.edit));
        SendMessageW(self.edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        self.redraw();
    }
    unsafe fn end_edit(&mut self) {
        if self.editing != 0 {
            self.focus_area = FocusArea::Files;
            self.editing = 0;
            ShowWindow(self.edit, SW_HIDE);
            self.redraw();
        }
    }
    unsafe fn submit(&mut self) {
        let mut buf = vec![0u16; 32768];
        let n = GetWindowTextW(self.edit, &mut buf);
        let value = String::from_utf16_lossy(&buf[..n as usize]);
        let kind = self.editing;
        self.end_edit();
        self.tab().present(self.h);
        if kind == 2 {
            let t = &mut self.tabs[self.index];
            if t.query.is_empty() {
                t.scope = t.path.clone();
            }
            let scope = t.scope.clone();
            if value.is_empty() {
                self.go(scope, 0);
            } else {
                let target = location::search(&value, &scope);
                let direction = if target == self.tab().path { 2 } else { 0 };
                self.go(target, direction);
            }
            return;
        }
        match location::resolve(&value, &self.tab().path) {
            Ok(p) if std::path::Path::new(&p).is_file() => {
                ShellExecuteW(
                    Some(self.h),
                    w!("open"),
                    &HSTRING::from(p),
                    None,
                    None,
                    SW_SHOW,
                );
            }
            Ok(p) => self.go(p, 0),
            Err(e) => self.error(&e),
        }
    }
    unsafe fn action(&mut self, id: &str, mut p: POINT) {
        if self.tabs.is_empty() {
            return;
        }
        if id != "address" && id != "search" {
            self.end_edit();
        }
        let i = id.get(1..).and_then(|s| s.parse::<usize>().ok());
        match id {
            "mkdir" | "text" if !self.tab().can_create() => return,
            "newtab" => {
                let path = self.settings.startup_path();
                let path = if std::path::Path::new(path).is_absolute() {
                    path.to_owned()
                } else {
                    location::resolve(path, &self.tab().path).unwrap_or_else(|_| path.to_owned())
                };
                if let Err(e) = self.add(path) {
                    self.error(&e.to_string());
                }
            }
            "newwindow" => {
                if let Ok(exe) = std::env::current_exe() {
                    std::process::Command::new(exe)
                        .arg(&self.tab().path)
                        .spawn();
                }
            }
            "restore" => {
                if let Some(path) = self.closed.pop() {
                    self.add(path);
                }
            }
            "address" => self.start_edit(1),
            "search" => self.start_edit(2),
            "back" | "forward" => {
                self.tabs[self.index]
                    .queued
                    .push_back(if id == "back" { -1 } else { 1 });
                self.run_history();
            }
            "up" => {
                if let Some(p) = self.tab().parent.clone() {
                    self.go(p, 0);
                }
            }
            "pc" => self.go(PC.into(), 0),
            "refresh" if self.on_home() => {
                self.tab()
                    .view
                    .inner
                    .GetCurrentView::<IShellView>()
                    .and_then(|v| v.Refresh());
                self.library.request(self.h, self.scale);
            }
            "refresh" if self.on_gallery() => {
                self.tab()
                    .view
                    .inner
                    .GetCurrentView::<IShellView>()
                    .and_then(|v| v.Refresh());
                self.gallery_library.request(self.h, true);
            }
            "icons" if self.on_gallery() => self.gallery_wheel(120, true),
            "details" if self.on_gallery() => self.gallery_wheel(-120, true),
            "clear" => self.go(self.tab().scope.clone(), 0),
            "refresh" if self.tab().results.is_some() => self.go(self.tab().path.clone(), 2),
            "refresh" if self.on_files() => self.files_refresh(),
            "navigation" => {
                self.side_visible = !self.side_visible;
                self.layout();
            }
            "panel" | "preview" => {
                let mode = if id == "panel" { 1 } else { 2 };
                self.panel = if self.panel == mode { 0 } else { mode };
                self.layout();
                self.tick();
            }
            "min" => {
                ShowWindow(self.h, SW_MINIMIZE);
            }
            "max" => {
                // Let WM_SIZE borrow App after the click handler has returned.
                let command = if IsZoomed(self.h).as_bool() {
                    SC_RESTORE
                } else {
                    SC_MAXIMIZE
                };
                PostMessageW(
                    Some(self.h),
                    WM_SYSCOMMAND,
                    WPARAM(command as usize),
                    LPARAM(0),
                );
            }
            "exit" => {
                PostMessageW(Some(self.h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            _ if id.starts_with('@') => self.go(id[1..].into(), 0),
            _ if id.starts_with('#') => self.switch(i.unwrap_or(0)),
            _ if id.starts_with('!') => self.close(i.unwrap_or(0)),
            "" => {}
            _ => {
                ClientToScreen(self.h, &mut p);
                if self.on_files() {
                    files::post_command(self.h, id, p);
                    return;
                }
                if let Err(e) = commands::run(self.h, &self.tab().view.inner, id, p) {
                    if e.code().0 as u32 != 0x800704c7 {
                        self.error(&e.to_string());
                    }
                }
            }
        }
    }
    unsafe fn key(&mut self, m: &MSG) -> bool {
        if self.tabs.is_empty() {
            return false;
        }
        if m.message == WM_KEYDOWN || m.message == WM_SYSKEYDOWN {
            self.hide_tip();
            let k = VIRTUAL_KEY(m.wParam.0 as u16);
            let ctrl = down(VK_CONTROL);
            let shift = down(VK_SHIFT);
            let alt = down(VK_MENU);
            if ctrl
                && shift
                && !alt
                && self.editing == 0
                && (!self.tab().custom_view() || self.on_files())
            {
                if let Some(mode) = k.0.checked_sub(VK_1.0).filter(|index| *index < 8) {
                    self.action(&format!("mode:{mode}"), POINT::default());
                    return true;
                }
            }
            if !ctrl && !alt {
                if k == VK_F6 || (k == VK_TAB && self.editing == 0 && self.tab().custom_view()) {
                    self.cycle_focus(shift, m);
                    return true;
                }
                if self.editing == 0 && self.area_key(k) {
                    return true;
                }
            }
            if self.editing != 0 {
                match k {
                    VK_RETURN => {
                        self.submit();
                        return true;
                    }
                    VK_ESCAPE if self.editing == 1 || m.hwnd == self.edit => {
                        self.end_edit();
                        self.tab().present(self.h);
                        return true;
                    }
                    _ => {}
                }
            }
            if !alt
                && self.editing == 0
                && self.focus_area == FocusArea::Files
                && self.on_files()
                && self.files_key(k, ctrl, shift)
            {
                return true;
            }
            if !alt
                && self.editing == 0
                && self.focus_area == FocusArea::Files
                && self.on_gallery()
                && self.gallery_key(k, ctrl, shift)
            {
                return true;
            }
            if !alt
                && self.editing == 0
                && self.focus_area == FocusArea::Files
                && self.on_home()
                && self.home_key(k, ctrl, shift)
            {
                return true;
            }
            let id = match (ctrl, alt, k) {
                (true, _, VK_T) if shift => "restore",
                (true, _, VK_T) => "newtab",
                (true, _, VK_W) => {
                    self.close(self.index);
                    return true;
                }
                (true, _, VK_TAB) => {
                    let n = self.tabs.len();
                    self.switch((self.index + if shift { n - 1 } else { 1 }) % n);
                    return true;
                }
                (true, _, VK_L) | (_, true, VK_D) | (_, _, VK_F4) if !alt || k == VK_D => "address",
                (true, _, VK_E | VK_F) | (_, _, VK_F3) => "search",
                (true, _, VK_N) if shift => "mkdir",
                (true, _, VK_N) => "newwindow",
                (_, true, VK_LEFT) => "back",
                (_, true, VK_RIGHT) => "forward",
                (_, true, VK_UP) => "up",
                (_, true, VK_P) if shift => "panel",
                (_, true, VK_P) => "preview",
                (_, _, VK_F5) | (true, _, VK_R) => "refresh",
                _ => "",
            };
            if !id.is_empty() {
                self.action(id, POINT::default());
                return true;
            }
        }
        self.editing == 0
            && !self.tab().custom_view()
            && self.focus_area.in_view()
            && self.tab().view.translate(m)
    }
}
