// Appended to an exact view.rs copy by geometry-check.ps1. Every timed paint
// calls Page::paint and the production GDI/media implementation.
thread_local! { static GEOMETRY_MAX:std::cell::Cell<std::time::Duration>=const{std::cell::Cell::new(std::time::Duration::ZERO)}; }
fn geometry_record(elapsed: std::time::Duration) {
    GEOMETRY_MAX.with(|v| v.set(v.get().max(elapsed)));
}
fn geometry_standard_settings() -> crate::options::Settings {
    let mut settings = crate::options::Settings::default();
    settings.set(crate::options::Key::Compact, 0);
    settings.set(crate::options::Key::ItemCheckboxes, 0);
    settings.set(crate::options::Key::IconsOnly, 0);
    settings
}
pub unsafe fn geometry_probe(out: &std::path::Path, windowed: bool) {
    use std::{fs, io::Write, time::Duration};
    let mut checks = fs::File::create(out.join("checks.csv")).unwrap();
    let mut timings = fs::File::create(out.join("timings.csv")).unwrap();
    writeln!(checks, "Check,Passed,Detail").unwrap();
    writeln!(
        timings,
        "Corpus,Count,Mode,Size,Action,Milliseconds,Measured,Final"
    )
    .unwrap();
    macro_rules! check {
        ($ok:expr,$name:expr,$detail:expr) => {{
            let ok = $ok;
            writeln!(checks, "{},{},{}", $name, ok, $detail).unwrap();
            checks.flush().unwrap();
            assert!(ok, "{}: {}", $name, $detail);
        }};
    }
    let width = 1100;
    let height = 700;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
    let dc = CreateCompatibleDC(None);
    let old = SelectObject(dc, bitmap.into());
    let body = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    let fixture = |count: usize| -> Arc<Vec<Entry>> {
        Arc::new(
            (0..count)
                .map(|i| {
                    let name=match i%4 {
            0=>format!("File{i:06}.txt"),
            1=>format!("Long unspaced_ProjectReport_QuarterlyReview_Number{i:06}_FinalVersion.pdf"),
            2=>format!("Документ за декабрь номер {i:06}.txt"),
            _=>format!("東京の写真アルバムとファイル番号{i:06}.png"),
        };
                    Entry {
                        path: out.join("synthetic").join(&name),
                        label: name.clone(),
                        name,
                        is_dir: false,
                        attributes: 0,
                        size: 0,
                        modified: 0,
                    }
                })
                .collect(),
        )
    };
    let paint = |page: &mut Page, entries: &Arc<Vec<Entry>>, scale: f32| {
        page.paint(
            dc,
            body,
            entries,
            scale,
            true,
            0,
            POINT { x: -1, y: -1 },
            false,
        );
        GdiFlush();
    };
    // Equal name/label fixtures preserve the published .3 filename baseline.
    // Its independent synchronous implementation is confined to 51 names.
    let small = fixture(51);
    let mut small_page = Page::default();
    small_page.set_settings(geometry_standard_settings());
    for scale in [1., 1.5] {
        for (mode, size) in [
            (1, 33),
            (1, 48),
            (1, 49),
            (1, 96),
            (1, 97),
            (1, 128),
            (1, 256),
            (2, 16),
            (2, 32),
            (3, 16),
            (4, 16),
            (6, 48),
            (8, 32),
        ] {
            small_page.set_mode(mode, size);
            small_page.scroll_to(0.);
            let start = Instant::now();
            loop {
                paint(&mut small_page, &small, scale);
                if small_page.geometry_status().2 {
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(15),
                    "small fixture did not settle mode={mode} size={size}"
                );
                std::thread::sleep(Duration::from_millis(2));
            }
            small_page.scroll_to(0.);
            let (expected, content, limit) =
                super::reference::probe_reference(dc, body, &small, mode, size, scale);
            for (index, rect) in expected.into_iter().enumerate() {
                check!(
                    small_page.item_rect(index) == Some(rect),
                    format!("original-rectangle-{scale}-{mode}-{size}-{index}"),
                    format!(
                        "actual={:?}; expected={rect:?}",
                        small_page.item_rect(index)
                    )
                    .replace(',', ";")
                );
            }
            check!(
                small_page.content == content && (small_page.limit - limit).abs() < 0.1,
                format!("original-extent-{scale}-{mode}-{size}"),
                format!("limit={} expected={limit}", small_page.limit)
            );
        }
    }
    drop(small_page);
    if out.join("native-rectangles.tsv").exists() {
        let (states, items, maximum) = geometry_native(dc, out);
        check!(
            states == 47 && maximum <= 1,
            "native-47-settled-states",
            format!("states={states}; items={items}; maximum-coordinate-error={maximum}")
        );
    }
    let large = fixture(100_000);
    let mut page = Page::default();
    page.set_settings(geometry_standard_settings());
    // First-paint and navigation responsiveness include real filename rendering.
    for (mode, size) in [(1, 48), (1, 96), (1, 256), (3, 16)] {
        page.set_mode(mode, size);
        page.scroll_to(0.);
        let start = Instant::now();
        paint(&mut page, &large, 1.);
        let elapsed = start.elapsed();
        let status = page.geometry_status();
        writeln!(
            timings,
            "mixed,100000,{mode},{size},cold-paint,{:.4},{},{}",
            elapsed.as_secs_f64() * 1000.,
            status.0,
            status.2
        )
        .unwrap();
        timings.flush().unwrap();
        check!(
            elapsed < Duration::from_millis(250),
            format!("cold-paint-{mode}-{size}"),
            format!("microseconds={}", elapsed.as_micros())
        );
        if mode == 3 {
            page.scroll_to(50.);
            let anchor = page.viewport_anchor().unwrap();
            let initial_width = page.cell;
            let start = Instant::now();
            loop {
                paint(&mut page, &large, 1.);
                let position =
                    (anchor.0 / page.rows_per_column) as f64 * page.cell as f64 - page.scroll;
                assert!(
                    (position - anchor.1).abs() < 0.1,
                    "partial List width moved the anchored column"
                );
                if page.cell != initial_width {
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "List width update timeout"
                );
                std::thread::sleep(Duration::from_millis(2));
            }
            check!(
                page.cell != initial_width,
                "partial-list-width-anchor",
                "first visible column keeps its viewport offset while name width grows"
            );
        }
        let mut maximum = Duration::ZERO;
        for _ in 0..20 {
            let start = Instant::now();
            page.wheel(-120);
            paint(&mut page, &large, 1.);
            maximum = maximum.max(start.elapsed());
        }
        writeln!(
            timings,
            "mixed,100000,{mode},{size},wheel-paint-maximum,{:.4},{},{}",
            maximum.as_secs_f64() * 1000.,
            page.geometry_status().0,
            page.geometry_status().2
        )
        .unwrap();
        check!(
            maximum < Duration::from_millis(250),
            format!("wheel-paint-{mode}-{size}"),
            format!("max-microseconds={}", maximum.as_micros())
        );
        let start = Instant::now();
        page.key(VK_END.0, false, false, large.len());
        paint(&mut page, &large, 1.);
        check!(
            start.elapsed() < Duration::from_millis(250),
            format!("end-destination-{mode}-{size}"),
            "no full prefix rebuild"
        );
        let end = Instant::now();
        while page
            .snapshot
            .as_ref()
            .is_none_or(|s| s.names.value(99_999) == 0)
        {
            paint(&mut page, &large, 1.);
            assert!(
                end.elapsed() < Duration::from_secs(5),
                "destination priority timeout"
            );
            std::thread::sleep(Duration::from_millis(4));
        }
        check!(
            page.snapshot.as_ref().unwrap().names.value(99_999) > 0,
            format!("destination-priority-{mode}-{size}"),
            format!("ms={:.2}", end.elapsed().as_secs_f64() * 1000.)
        );
        page.cursor = None;
    }
    // Holding a gesture leases exactly one immutable set of item/row metrics.
    page.set_mode(1, 48);
    page.scroll_to(50.);
    paint(&mut page, &large, 1.);
    let mut gesture = super::input::Input::default();
    let start = POINT {
        x: page.content.left + 1,
        y: page.content.top + 1,
    };
    let end = POINT {
        x: page.content.left + page.item_width + 8,
        y: page.content.top + 200,
    };
    gesture.press(&mut page, start, None, false, false, large.len());
    gesture.move_to(&mut page, end, (4, 4), large.len());
    page.set_layout_frozen(gesture.active());
    check!(
        gesture.rectangle() && !page.selected.is_empty(),
        "held-real-rectangle-selection",
        "production Input resolves selected entries before worker commits"
    );
    let frozen: Vec<_> = page
        .visible
        .iter()
        .map(|(i, _)| (*i, page.item_rect(*i)))
        .collect();
    let selected_paths: Vec<_> = page
        .selected
        .iter()
        .map(|i| large[*i].path.clone())
        .collect();
    let held = Instant::now();
    while held.elapsed() < Duration::from_millis(250) {
        paint(&mut page, &large, 1.);
        gesture.paint(&page, dc, body, true, 0x805020);
        check!(
            frozen.iter().all(|(i, r)| page.item_rect(*i) == *r),
            "held-rectangles",
            "worker may finish; geometry must stay leased"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let anchor = page.viewport_anchor().unwrap();
    gesture.finish(&mut page, large.len());
    page.set_layout_frozen(gesture.active());
    paint(&mut page, &large, 1.);
    let position = page.row_top(anchor.0 / page.columns) - page.scroll;
    check!(
        (position - anchor.1).abs() < 0.1,
        "release-anchor",
        "first visible row keeps its viewport offset"
    );
    check!(
        selected_paths
            == page
                .selected
                .iter()
                .map(|i| large[*i].path.clone())
                .collect::<Vec<_>>(),
        "release-path-selection",
        "geometry commits preserve selected paths"
    );
    // OLE has its own lease after Input transfers/relinquishes capture. A font
    // broadcast cancels the ticket but must not clear held rectangles.
    page.cursor = None;
    page.set_external_layout_frozen(true);
    let frozen: Vec<_> = page
        .visible
        .iter()
        .map(|(i, _)| (*i, page.item_rect(*i)))
        .collect();
    page.invalidate_fonts();
    paint(&mut page, &large, 1.);
    check!(
        page.model_updates_frozen() && frozen.iter().all(|(i, r)| page.item_rect(*i) == *r),
        "ole-font-change-holds-rectangles",
        "external lease survives capture release and font invalidation"
    );
    check!(
        !page.geometry_status().2,
        "cancelled-font-generation-provisional",
        "held stale snapshot must not report current final geometry"
    );
    let anchor = page.viewport_anchor().unwrap();
    page.set_external_layout_frozen(false);
    paint(&mut page, &large, 1.);
    check!(
        !page.model_updates_frozen()
            && (page.row_top(anchor.0 / page.columns) - page.scroll - anchor.1).abs() < 0.1,
        "ole-unfreeze-anchor",
        "modal cancellation/release resumes commits without changing viewport offset"
    );
    let anchor = page.viewport_anchor().unwrap();
    page.invalidate_layout();
    paint(&mut page, &large, 1.);
    check!(
        (page.row_top(anchor.0 / page.columns) - page.scroll - anchor.1).abs() < 0.1,
        "invalidation-preserves-anchor",
        "save the measured viewport position before clearing row metrics"
    );
    // Pause must stop new measurements, rather than just stop painting them.
    page.pause();
    std::thread::sleep(Duration::from_millis(50));
    let before = page.metrics.probe_counts();
    let cpu_before = geometry_cpu();
    std::thread::sleep(Duration::from_millis(300));
    let after = page.metrics.probe_counts();
    let cpu = geometry_cpu().saturating_sub(cpu_before);
    check!(
        before.0 == after.0 && after.1,
        "hidden-worker-sleep",
        format!("before={} after={} sleeping={}", before.0, after.0, after.1)
    );
    check!(
        cpu < 500_000,
        "hidden-idle-cpu",
        format!("milliseconds={:.3}", cpu as f64 / 10000.)
    );
    // Navigation/generation changes must reject ready messages from the old
    // 100k snapshot even if its final batch was pending during the gesture.
    page.invalidate_layout();
    page.set_mode(1, 96);
    let start = Instant::now();
    loop {
        paint(&mut page, &small, 1.);
        if page.geometry_status().2 {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(2));
    }
    check!(
        page.snapshot.as_ref().unwrap().names.len == small.len()
            && page.snapshot.as_ref().unwrap().ticket == page.ticket,
        "no-stale-navigation-result",
        "new names identity and generation only"
    );
    // Fully settle each actual 100k corpus, recording the background cost
    // separately from UI paint latency. Rendering during settlement remains real.
    for (mode, size) in [(1, 48), (1, 96), (1, 256), (3, 16)] {
        page.invalidate_layout();
        page.set_mode(mode, size);
        page.cursor = None;
        page.scroll_to(0.);
        let start = Instant::now();
        let mut worst = Duration::ZERO;
        let mut frames = 0;
        loop {
            let frame = Instant::now();
            paint(&mut page, &large, 1.);
            worst = worst.max(frame.elapsed());
            frames += 1;
            if page.geometry_status().2 {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(150),
                "full settlement timeout mode={mode} size={size} status={:?}",
                page.geometry_status()
            );
            std::thread::sleep(Duration::from_millis(16));
        }
        let status = page.geometry_status();
        writeln!(
            timings,
            "mixed,100000,{mode},{size},fully-settled,{:.4},{},{}",
            start.elapsed().as_secs_f64() * 1000.,
            status.0,
            status.2
        )
        .unwrap();
        writeln!(
            timings,
            "mixed,100000,{mode},{size},settlement-paint-maximum,{:.4},{},{}",
            worst.as_secs_f64() * 1000.,
            status.0,
            status.2
        )
        .unwrap();
        timings.flush().unwrap();
        check!(
            status.0 == 100_000 && status.2 && !status.3,
            format!("full-settled-{mode}-{size}"),
            format!(
                "frames={frames}; wall-ms={:.2}; max-paint-ms={:.2}",
                start.elapsed().as_secs_f64() * 1000.,
                worst.as_secs_f64() * 1000.
            )
        );
        check!(
            worst < Duration::from_millis(250),
            format!("settlement-responsiveness-{mode}-{size}"),
            format!("maximum-paint-ms={:.2}", worst.as_secs_f64() * 1000.)
        );
        if mode == 1 {
            let snapshot = page.snapshot.as_ref().unwrap();
            let mut prefix = 0i64;
            for row in 0..snapshot.rows.len {
                let max = snapshot
                    .names
                    .range_max(row * page.columns..((row + 1) * page.columns).min(100_000))
                    .max(1);
                assert_eq!(page.row_top(row), prefix as f64);
                prefix += i64::from(page.px(size + 21 + (max as i32 - 1) * 15));
            }
            check!(
                page.row_top(snapshot.rows.len) == prefix as f64,
                format!("all-row-prefixes-{size}"),
                "persistent index agrees with independent linear fold"
            );
        }
        if mode == 1 && size == 48 {
            let measured = page.metrics.probe_counts().0;
            for size in [50, 54, 58, 48] {
                page.set_mode(1, size);
                paint(&mut page, &large, 1.);
            }
            check!(
                page.metrics.probe_counts().0 == measured,
                "effective-width-cache",
                "48/50/54/58 share exact font and physical label width"
            );
        }
        if mode == 3 {
            page.scroll_to(50.);
            let file = out.join("frames/list-100k.bmp");
            paint(&mut page, &large, 1.);
            geometry_bitmap(&file, &info, bits, width, height);
        }
        if mode == 1 {
            geometry_bitmap(
                &out.join(format!("frames/icon-{size}-100k.bmp")),
                &info,
                bits,
                width,
                height,
            );
        }
    }
    let geometry_max = GEOMETRY_MAX.with(|v| v.get());
    check!(
        geometry_max < Duration::from_millis(8),
        "geometry-scheduling-and-adoption",
        format!("maximum-microseconds={}", geometry_max.as_micros())
    );
    writeln!(
        timings,
        "mixed,100000,0,0,geometry-scheduling-maximum,{:.4},0,true",
        geometry_max.as_secs_f64() * 1000.
    )
    .unwrap();
    if windowed {
        geometry_window(&large, out);
    }
    page.pause();
    std::thread::sleep(Duration::from_millis(50));
    let before = page.metrics.probe_counts();
    std::thread::sleep(Duration::from_millis(150));
    check!(
        before == page.metrics.probe_counts() && before.1,
        "final-idle-worker",
        "no new measurements and condition-variable wait"
    );
    drop(page);
    SelectObject(dc, old);
    DeleteObject(bitmap.into());
    DeleteDC(dc);
}
unsafe fn geometry_native(dc: HDC, out: &std::path::Path) -> (usize, usize, i32) {
    use std::{io::Write, time::Duration};
    let names: Vec<_> = ["A00".to_string(), "A01".to_string(), "B00.png".to_string()]
        .into_iter()
        .chain((0..48).map(|i| format!("Document{i:02}.txt")))
        .collect();
    let entries = Arc::new(
        names
            .iter()
            .enumerate()
            .map(|(i, name)| Entry {
                path: name.into(),
                name: name.clone(),
                label: name.clone(),
                is_dir: i < 2,
                attributes: if i < 2 { 16 } else { 0 },
                size: 0,
                modified: 0,
            })
            .collect(),
    );
    let mut file = std::fs::File::create(out.join("native-comparison.csv")).unwrap();
    writeln!(
        file,
        "State,Name,LeftDifference,TopDifference,RightDifference,BottomDifference,Maximum"
    )
    .unwrap();
    let text = std::fs::read_to_string(out.join("native-rectangles.tsv")).unwrap();
    let mut page = Page::default();
    let mut body = RECT::default();
    page.set_settings(geometry_standard_settings());
    let mut state = String::new();
    let (mut states, mut items, mut maximum) = (0, 0, 0);
    let clip = |rect: RECT, body: RECT| RECT {
        left: rect.left.max(body.left),
        top: rect.top.max(body.top),
        right: rect.right.min(body.right),
        bottom: rect.bottom.min(body.bottom),
    };
    for line in text.lines() {
        let fields: Vec<_> = line.split('\t').collect();
        let number = |i: usize| fields[i].parse::<i32>().unwrap();
        if fields[0] == "S" {
            state = fields[1].to_string();
            states += 1;
            body = RECT {
                right: number(4),
                bottom: number(5),
                ..Default::default()
            };
            page.set_mode(number(2), number(3));
            page.cursor = None;
            page.scroll_to(0.);
            let start = Instant::now();
            loop {
                page.paint(
                    dc,
                    body,
                    &entries,
                    1.,
                    true,
                    0,
                    POINT { x: -1, y: -1 },
                    false,
                );
                if page.geometry_status().2 {
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "native fixture did not settle {state}"
                );
                std::thread::sleep(Duration::from_millis(2));
            }
            page.scroll_to(0.);
        } else {
            let index = names.iter().position(|s| s == fields[1]).unwrap();
            let expected = clip(
                RECT {
                    left: number(2),
                    top: number(3),
                    right: number(2) + number(4),
                    bottom: number(3) + number(5),
                },
                body,
            );
            if expected.right <= expected.left || expected.bottom <= expected.top {
                continue;
            }
            let actual = clip(page.item_rect(index).unwrap(), body);
            let d = [
                actual.left - expected.left,
                actual.top - expected.top,
                actual.right - expected.right,
                actual.bottom - expected.bottom,
            ];
            let difference = d.iter().map(|v| v.abs()).max().unwrap();
            maximum = maximum.max(difference);
            items += 1;
            writeln!(
                file,
                "{state},{},{},{},{},{},{difference}",
                fields[1], d[0], d[1], d[2], d[3]
            )
            .unwrap();
        }
    }
    (states, items, maximum)
}
unsafe fn geometry_bitmap(
    path: &std::path::Path,
    info: &BITMAPINFO,
    bits: *mut core::ffi::c_void,
    width: i32,
    height: i32,
) {
    GdiFlush();
    let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), (width * height * 4) as usize);
    let mut data = Vec::new();
    data.extend_from_slice(b"BM");
    data.extend_from_slice(&(54u32 + pixels.len() as u32).to_le_bytes());
    data.extend_from_slice(&[0; 4]);
    data.extend_from_slice(&54u32.to_le_bytes());
    data.extend_from_slice(std::slice::from_raw_parts(
        (&info.bmiHeader as *const BITMAPINFOHEADER).cast::<u8>(),
        40,
    ));
    data.extend_from_slice(pixels);
    std::fs::write(path, data).unwrap();
}
fn geometry_cpu() -> u64 {
    unsafe {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn GetProcessTimes(
                process: isize,
                creation: *mut u64,
                exit: *mut u64,
                kernel: *mut u64,
                user: *mut u64,
            ) -> i32;
        }
        let (mut c, mut e, mut k, mut u) = (0, 0, 0, 0);
        assert_ne!(
            GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u),
            0
        );
        k + u
    }
}
struct GeometryWindow {
    page: Page,
    entries: Arc<Vec<Entry>>,
    paints: usize,
    maximum: std::time::Duration,
}
unsafe extern "system" fn geometry_proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::*;
    if message == WM_NCCREATE {
        let create = &*(l.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
    }
    let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut GeometryWindow;
    if state.is_null() {
        return DefWindowProcW(hwnd, message, w, l);
    }
    let state = &mut *state;
    match message {
        WM_PAINT | WM_PRINTCLIENT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = if message == WM_PAINT {
                BeginPaint(hwnd, &mut ps)
            } else {
                HDC(w.0 as _)
            };
            let mut body = RECT::default();
            GetClientRect(hwnd, &mut body);
            let start = Instant::now();
            state.page.paint(
                dc,
                body,
                &state.entries,
                1.,
                true,
                0,
                POINT { x: -1, y: -1 },
                false,
            );
            GdiFlush();
            state.maximum = state.maximum.max(start.elapsed());
            state.paints += 1;
            if message == WM_PAINT {
                EndPaint(hwnd, &ps);
            }
            return LRESULT(0);
        }
        crate::WM_APP_FILES_MEDIA => {
            InvalidateRect(Some(hwnd), None, false);
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            if w.0 & 8 != 0 {
                state.page.zoom((w.0 >> 16) as i16 as i32);
            } else {
                state.page.wheel((w.0 >> 16) as i16 as i32);
            }
            InvalidateRect(Some(hwnd), None, false);
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            state
                .page
                .key(w.0 as u16, false, false, state.entries.len());
            InvalidateRect(Some(hwnd), None, false);
            return LRESULT(0);
        }
        0x8066 => {
            state.page.set_mode(w.0 as i32, l.0 as i32);
            InvalidateRect(Some(hwnd), None, false);
            return LRESULT(0);
        }
        0x8067 => {
            state.page.set_layout_frozen(w.0 != 0);
            InvalidateRect(Some(hwnd), None, false);
            return LRESULT(0);
        }
        0x8068 => {
            return LRESULT(state.page.geometry_status().0 as isize);
        }
        WM_CLOSE => {
            state.page.pause();
            DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, message, w, l)
}
unsafe fn geometry_window(entries: &Arc<Vec<Entry>>, out: &std::path::Path) {
    use std::{io::Write, time::Duration};
    use windows::Win32::UI::WindowsAndMessaging::*;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetThreadDesktop(thread: u32) -> isize;
        fn GetUserObjectInformationW(
            object: isize,
            index: i32,
            information: *mut core::ffi::c_void,
            length: u32,
            needed: *mut u32,
        ) -> i32;
    }
    let mut desktop = [0u16; 256];
    let mut needed = 0;
    assert_ne!(
        GetUserObjectInformationW(
            GetThreadDesktop(GetCurrentThreadId()),
            2,
            desktop.as_mut_ptr().cast(),
            512,
            &mut needed
        ),
        0
    );
    let name =
        String::from_utf16_lossy(&desktop[..desktop.iter().position(|c| *c == 0).unwrap_or(256)]);
    assert!(
        name.starts_with("RustParity"),
        "Windowed regression requires an owned hidden RustParity desktop"
    );
    let class = windows::core::w!("GeometryScaleProbe");
    assert_ne!(
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(geometry_proc),
            lpszClassName: class,
            ..Default::default()
        }),
        0
    );
    let mut state = Box::new(GeometryWindow {
        page: Page::default(),
        entries: entries.clone(),
        paints: 0,
        maximum: Duration::ZERO,
    });
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        class,
        windows::core::w!("100k filename geometry regression"),
        WS_OVERLAPPEDWINDOW,
        0,
        0,
        1116,
        739,
        None,
        None,
        None,
        Some((&mut *state as *mut GeometryWindow).cast()),
    )
    .unwrap();
    state.page.set_owner(hwnd);
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    InvalidateRect(Some(hwnd), None, false);
    let owner = hwnd.0 as usize;
    let control = std::thread::spawn(move || {
        let hwnd = HWND(owner as _);
        let send = |message, w, l| -> (f64, usize) {
            let mut result = 0;
            let start = Instant::now();
            assert_ne!(
                SendMessageTimeoutW(
                    hwnd,
                    message,
                    WPARAM(w),
                    LPARAM(l),
                    SMTO_ABORTIFHUNG,
                    200,
                    Some(&mut result)
                )
                .0,
                0,
                "UI dispatch exceeded 200ms message={message}"
            );
            (start.elapsed().as_secs_f64() * 1000., result)
        };
        let result = std::panic::catch_unwind(|| {
            let mut samples = Vec::new();
            for (mode, size) in [(1, 48), (1, 96), (1, 256), (3, 16)] {
                send(0x8066, mode, size);
                for i in 0..40 {
                    let delta = if i % 7 == 0 { 120i32 } else { -120 };
                    let start = Instant::now();
                    send(
                        WM_MOUSEWHEEL,
                        ((delta as u16 as usize) << 16)
                            | if mode == 1 && i % 7 == 0 { 8 } else { 0 },
                        0,
                    );
                    let (ping, _) = send(WM_NULL, 0, 0);
                    samples.push((mode, size, i, start.elapsed().as_secs_f64() * 1000., ping));
                    std::thread::sleep(Duration::from_millis(20));
                }
                send(0x8067, 1, 0);
                send(WM_KEYDOWN, VK_END.0 as usize, 0);
                std::thread::sleep(Duration::from_millis(100));
                send(0x8067, 0, 0);
            }
            samples
        });
        PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        result
    });
    let mut message = MSG::default();
    while GetMessageW(&mut message, None, 0, 0).as_bool() {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    let samples = control.join().unwrap().unwrap();
    let mut file = std::fs::File::create(out.join("window-messages.csv")).unwrap();
    writeln!(
        file,
        "Mode,Size,Sample,WheelDispatchMilliseconds,PingMilliseconds"
    )
    .unwrap();
    for (mode, size, index, dispatch, ping) in samples {
        writeln!(file, "{mode},{size},{index},{dispatch:.4},{ping:.4}").unwrap();
    }
    assert!(state.paints > 50, "real WM_PAINT dispatch missing");
    std::fs::write(
        out.join("window-summary.txt"),
        format!(
            "desktop={name}\npaints={}\nmaximum-paint-ms={:.4}\n",
            state.paints,
            state.maximum.as_secs_f64() * 1000.
        ),
    )
    .unwrap();
}
