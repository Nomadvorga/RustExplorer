use super::*;
use std::mem::size_of_val;

pub(crate) fn require_hidden_desktop() -> String {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetThreadDesktop(thread: u32) -> *mut std::ffi::c_void;
        fn GetUserObjectInformationW(
            handle: *mut std::ffi::c_void,
            index: i32,
            value: *mut std::ffi::c_void,
            length: u32,
            needed: *mut u32,
        ) -> i32;
    }
    unsafe {
        let mut text = [0u16; 256];
        let mut needed = 0;
        assert_ne!(
            GetUserObjectInformationW(
                GetThreadDesktop(GetCurrentThreadId()),
                2,
                text.as_mut_ptr().cast(),
                size_of_val(&text) as u32,
                &mut needed
            ),
            0
        );
        let name = String::from_utf16_lossy(text.split(|&c| c == 0).next().unwrap());
        assert!(
            name.starts_with("RustParity"),
            "A hidden test desktop is required: {name}"
        );
        name
    }
}

fn rows(disabled: &[bool]) -> Vec<Row> {
    disabled
        .iter()
        .enumerate()
        .map(|(i, &disabled)| Row {
            id: i.to_string(),
            title: format!("Command {i}"),
            disabled,
            ..Default::default()
        })
        .collect()
}

fn layout<'a>(body: &'a [Row], strip: &'a [Row], strip_first: bool) -> Menu<'a> {
    Menu::layout(
        body,
        strip,
        false,
        96,
        if strip_first { i32::MAX } else { 0 },
        Style::Context,
    )
}

#[test]
#[ignore = "requires an owned RustParity desktop; use tools/disabled-context-check.ps1"]
fn keyboard_preserves_body_and_strip_order_while_skipping_disabled() {
    require_hidden_desktop();
    assert!(!Row::default().disabled);
    let body = rows(&[true, false, true, false]);
    let strip = rows(&[true, false, true, false]);
    for strip_first in [false, true] {
        let menu = layout(&body, &strip, strip_first);
        assert_eq!(menu.strip, 4);
        assert_eq!(menu.strip_first, strip_first);
        assert_eq!(menu.items[0].row.id, "0");
        assert_eq!(menu.items[4].row.id, "0");
        assert_eq!(menu.items[4].rect.top < menu.items[0].rect.top, strip_first);
        for (start, key, expected) in [
            (None, VK_HOME, if strip_first { 5 } else { 1 }),
            (None, VK_END, if strip_first { 3 } else { 7 }),
            (None, VK_DOWN, if strip_first { 5 } else { 1 }),
            (None, VK_UP, if strip_first { 3 } else { 7 }),
            (Some(1), VK_DOWN, 3),
            (Some(3), VK_DOWN, 5),
            (Some(5), VK_DOWN, 1),
            (Some(7), VK_DOWN, 1),
            (Some(1), VK_UP, 7),
            (Some(5), VK_UP, 3),
            (Some(5), VK_TAB, 7),
            (Some(7), VK_TAB, 1),
            (Some(5), VK_RIGHT, 7),
            (Some(7), VK_RIGHT, 5),
            (Some(5), VK_LEFT, 7),
            (Some(7), VK_LEFT, 5),
        ] {
            menu.hot.set(start);
            menu.key(key);
            assert_eq!(
                menu.hot.get(),
                Some(expected),
                "strip_first={strip_first} start={start:?} key={key:?}"
            );
            assert!(menu.keyboard.get());
        }
    }
}

#[test]
#[ignore = "requires an owned RustParity desktop; use tools/disabled-context-check.ps1"]
fn every_disabled_mask_has_bounded_keyboard_navigation() {
    require_hidden_desktop();
    for mask in 0..64u32 {
        let body = rows(&(0..3).map(|i| mask & (1 << i) != 0).collect::<Vec<_>>());
        let strip = rows(&(3..6).map(|i| mask & (1 << i) != 0).collect::<Vec<_>>());
        for strip_first in [false, true] {
            let menu = layout(&body, &strip, strip_first);
            for start in [
                None,
                Some(0),
                Some(1),
                Some(2),
                Some(3),
                Some(4),
                Some(5),
                Some(99),
            ] {
                for key in [
                    VK_HOME, VK_END, VK_TAB, VK_DOWN, VK_UP, VK_LEFT, VK_RIGHT, VK_RETURN, VK_SPACE,
                ] {
                    menu.hot.set(start);
                    menu.done.set(false);
                    menu.chosen.set(None);
                    menu.key(key);
                    if let Some(i) = menu.hot.get() {
                        assert!(i < 6 && mask & (1 << i) == 0);
                    }
                    if let Some(i) = menu.chosen.get() {
                        assert!(i < 6 && mask & (1 << i) == 0);
                    }
                    if matches!(key, VK_HOME | VK_END | VK_TAB | VK_DOWN | VK_UP) {
                        assert_eq!(menu.hot.get().is_none(), mask == 63);
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "requires an owned RustParity desktop; use tools/disabled-context-check.ps1"]
fn empty_all_disabled_and_single_region_menus_remain_usable() {
    require_hidden_desktop();
    let disabled = rows(&[true, true]);
    let enabled = rows(&[false]);
    for (body, strip) in [
        (&[][..], &[][..]),
        (&disabled[..], &[][..]),
        (&[][..], &disabled[..]),
        (&disabled[..], &disabled[..]),
    ] {
        let menu = layout(body, strip, true);
        for key in [
            VK_HOME, VK_END, VK_DOWN, VK_UP, VK_TAB, VK_LEFT, VK_RIGHT, VK_PRIOR, VK_NEXT,
            VK_SPACE, VK_RETURN,
        ] {
            menu.key(key);
            assert_eq!(menu.hot.get(), None);
            assert_eq!(menu.chosen.get(), None);
            assert!(!menu.done.get());
        }
        menu.key(VK_ESCAPE);
        assert!(menu.done.get());
    }
    for (body, strip) in [
        (&enabled[..], &disabled[..]),
        (&disabled[..], &enabled[..]),
        (&[][..], &enabled[..]),
        (&enabled[..], &[][..]),
    ] {
        let menu = layout(body, strip, true);
        for key in [VK_HOME, VK_END, VK_DOWN, VK_UP, VK_TAB] {
            menu.key(key);
            assert!(menu.hot.get().is_some_and(|i| menu.enabled(i)));
        }
    }
}

#[test]
#[ignore = "requires an owned RustParity desktop; use tools/disabled-context-check.ps1"]
fn paged_navigation_and_mouse_hits_use_the_displayed_indices() {
    require_hidden_desktop();
    let body = rows(&[true, false, true, true, false, true, true, false, true]);
    let mut menu = layout(&body, &[], false);
    menu.page = 3;
    menu.height = 104;
    for (key, expected) in [
        (VK_HOME, 1),
        (VK_NEXT, 4),
        (VK_NEXT, 7),
        (VK_NEXT, 7),
        (VK_PRIOR, 4),
        (VK_PRIOR, 1),
    ] {
        menu.key(key);
        assert_eq!(menu.hot.get(), Some(expected));
        assert!(menu.visible().contains(&expected));
    }
    menu.first.set(0);
    menu.scroll(2);
    assert_eq!(menu.first.get(), 2);
    let point = |y| LPARAM(((y as isize) << 16) | 80);
    assert_eq!(menu.hit_item(point(20)), Some(2));
    assert_eq!(menu.hit(point(20)), None);
    assert_eq!(menu.hit(point(84)), Some(4));
}

unsafe fn panel<'a>(body: &'a [Row], strip: &'a [Row], dark: bool) -> Panel<'a> {
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(window),
        hInstance: HINSTANCE(GetModuleHandleW(None).unwrap().0),
        lpszClassName: w!("RustExplorer.ContextPopup"),
        ..Default::default()
    });
    let menu = Menu::layout(body, strip, dark, 96, i32::MAX, Style::Context);
    Panel::open(HWND::default(), menu, 40, 40, None).unwrap()
}

#[test]
#[ignore = "requires an owned RustParity desktop; use tools/disabled-context-check.ps1"]
fn real_window_mouse_messages_cannot_hover_press_or_choose_disabled_rows() {
    require_hidden_desktop();
    unsafe {
        let body = rows(&[true, false]);
        let strip = rows(&[true, false]);
        let panel = panel(&body, &strip, false);
        for index in [0, 2] {
            let r = panel.menu.items[index].rect;
            let point = LPARAM(
                ((((r.top + r.bottom) / 2) as isize) << 16) | ((r.left + r.right) / 2) as isize,
            );
            assert_eq!(panel.menu.hit_item(point), Some(index));
            for message in [
                WM_MOUSEMOVE,
                WM_LBUTTONDOWN,
                WM_LBUTTONUP,
                WM_RBUTTONDOWN,
                WM_RBUTTONUP,
            ] {
                SendMessageW(panel.h, message, Some(WPARAM(0)), Some(point));
                assert_eq!(panel.menu.hot.get(), None);
                assert_eq!(panel.menu.pressed.get(), None);
                assert_eq!(panel.choice(), None);
                assert!(!panel.menu.done.get());
            }
            // Defend at the final boundary even if a stale index is injected.
            panel.menu.hot.set(Some(index));
            panel.menu.key(VK_RETURN);
            assert!(!panel.menu.done.get());
            panel.menu.chosen.set(Some(index));
            assert_eq!(panel.choice(), None);
            panel.menu.chosen.set(None);
        }
        let r = panel.menu.items[1].rect;
        let point = LPARAM(((((r.top + r.bottom) / 2) as isize) << 16) | 80);
        SendMessageW(panel.h, WM_LBUTTONDOWN, Some(WPARAM(0)), Some(point));
        SendMessageW(panel.h, WM_LBUTTONUP, Some(WPARAM(0)), Some(point));
        assert_eq!(panel.choice().as_deref(), Some("1"));
    }
}

#[test]
#[ignore = "requires an owned RustParity desktop; use tools/disabled-context-check.ps1"]
fn disabled_parents_do_not_open_and_child_focus_skips_disabled_rows() {
    require_hidden_desktop();
    unsafe {
        let mut body = rows(&[true, false]);
        for row in &mut body {
            row.children = rows(&[true, false]);
            row.submenu = true;
        }
        let panel = panel(&body, &[], false);
        let work = rect(0, 0, 1600, 1000);
        assert!(panel.submenu(0, work, false).is_none());
        assert!(panel.submenu(99, work, true).is_none());
        let child = panel.submenu(1, work, true).unwrap();
        assert_eq!(child.menu.hot.get(), Some(1));
        child.menu.key(VK_RETURN);
        assert_eq!(child.choice().as_deref(), Some("1"));
    }
}

unsafe fn pixels(menu: &Menu<'_>) -> Vec<u32> {
    let screen = GetDC(None);
    let dc = CreateCompatibleDC(Some(screen));
    let mut bits = std::ptr::null_mut();
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: menu.width,
            biHeight: -menu.height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let bitmap = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
    let old = SelectObject(dc, bitmap.into());
    menu.paint(dc);
    GdiFlush();
    let result =
        std::slice::from_raw_parts(bits.cast::<u32>(), (menu.width * menu.height) as usize)
            .to_vec();
    SelectObject(dc, old);
    let _ = DeleteObject(bitmap.into());
    let _ = DeleteDC(dc);
    ReleaseDC(None, screen);
    result
}

#[test]
#[ignore = "requires an owned RustParity desktop; use tools/disabled-context-check.ps1"]
fn disabled_paint_mutes_text_vector_image_check_and_arrow_without_hover() {
    require_hidden_desktop();
    unsafe {
        let mut body = rows(&[true, true]);
        body[0].id = "copy".into();
        body[0].icon = "\u{e8c8}".into();
        body[0].checked = true;
        body[0].submenu = true;
        body[0].hint = "Ctrl+C".into();
        body[1].image =
            crate::sidebar::Icon(CopyIcon(LoadIconW(None, IDI_INFORMATION).unwrap()).unwrap());
        let mut strip = rows(&[true]);
        strip[0].id = "delete".into();
        strip[0].icon = "\u{e74d}".into();
        for dark in [false, true] {
            let menu = Menu::layout(&body, &strip, dark, 96, i32::MAX, Style::Context);
            let image = pixels(&menu);
            menu.hot.set(Some(0));
            menu.keyboard.set(true);
            menu.pressed.set(Some(0));
            assert_eq!(
                pixels(&menu),
                image,
                "disabled keyboard/press paint changed"
            );
            menu.keyboard.set(false);
            assert_eq!(pixels(&menu), image, "disabled hover paint changed");
            let muted = if dark { 0x8f } else { 0xa0 };
            let background = if dark { 0x2b } else { 0xf9 };
            let width = menu.width;
            let sample = |area: RECT| -> usize {
                (area.top..area.bottom)
                    .flat_map(|y| (area.left..area.right).map(move |x| (y * width + x) as usize))
                    .filter(|&i| {
                        let channels = [0, 8, 16].map(|shift| (image[i] >> shift) & 255);
                        if dark {
                            channels.iter().all(|&c| c <= muted + 2)
                                && channels.iter().any(|&c| c > background + 8)
                        } else {
                            channels.iter().all(|&c| c + 2 >= muted)
                                && channels.iter().any(|&c| c + 8 < background)
                        }
                    })
                    .count()
            };
            let r = menu.items[0].rect;
            assert!(sample(rect(12, r.top, 32, r.bottom)) > 0, "vector/check");
            assert!(sample(rect(43, r.top, 220, r.bottom)) > 0, "title");
            assert!(
                sample(rect(menu.width - 27, r.top, menu.width - 6, r.bottom)) > 0,
                "arrow"
            );
            let r = menu.items[1].rect;
            assert!(sample(rect(15, r.top, 31, r.bottom)) > 0, "native image");
            let r = menu.items[2].rect;
            assert!(
                sample(rect(r.left, r.top + 9, r.right, r.top + 25)) > 0,
                "strip icon"
            );
            if let Some(out) = std::env::var_os("RE_UI_OUT") {
                let path = std::path::PathBuf::from(out).join(if dark {
                    "disabled-dark.bmp"
                } else {
                    "disabled-light.bmp"
                });
                let length = (menu.width * menu.height * 4) as u32;
                let mut bmp = Vec::new();
                bmp.extend(b"BM");
                bmp.extend((54 + length).to_le_bytes());
                bmp.extend([0; 4]);
                bmp.extend(54u32.to_le_bytes());
                bmp.extend(40u32.to_le_bytes());
                bmp.extend(menu.width.to_le_bytes());
                bmp.extend((-menu.height).to_le_bytes());
                bmp.extend(1u16.to_le_bytes());
                bmp.extend(32u16.to_le_bytes());
                bmp.extend([0; 24]);
                for pixel in &image {
                    bmp.extend(pixel.to_le_bytes());
                }
                std::fs::write(path, bmp).unwrap();
            }
        }
        let mut filters = rows(&[true]);
        filters[0].checked = true;
        let menu = Menu::layout(&filters, &[], true, 96, i32::MAX, Style::Filter);
        let image = pixels(&menu);
        let bounds = menu.items[0].rect;
        let mut marked = false;
        for y in bounds.top..bounds.bottom {
            for x in 13..29 {
                let color = image[(y * menu.width + x) as usize];
                let channels = [0, 8, 16].map(|shift| (color >> shift) & 255);
                assert!(
                    channels.iter().all(|&c| c <= 0x91),
                    "disabled filter check used enabled ink"
                );
                marked |= channels.iter().any(|&c| c > 0x40);
            }
        }
        assert!(marked, "disabled filter check was omitted");
    }
}
