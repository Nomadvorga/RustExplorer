//! Optional, read-only Everything 1.4.1+ IPC backend. Protocol and constants:
//! https://www.voidtools.com/support/everything/sdk/ipc/ (everything_ipc.h).
//!
//! Only the default, already-running instance with a loaded NTFS index is
//! used. Only exact matching candidates are checked on disk for current result
//! metadata. Configured exclusions and freshness
//! apply; this is not a promise to enumerate files absent from that index.
//! Other volumes/providers use the scanner. There is no SDK DLL dependency.

use super::{wide_path, Hit, Output, EVERYTHING, INCOMPLETE};
use std::{
    collections::HashMap,
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::{atomic::Ordering, OnceLock},
    time::{Duration, Instant},
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Storage::FileSystem::GetFileAttributesW,
        System::{DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW},
        UI::WindowsAndMessaging::*,
    },
};

const REPLY_ID: usize = 0x52584546;
const PAGE_SIZE: u32 = 256;
const FULL_PATH: u32 = 4;
const ATTRIBUTES: u32 = 0x100;
const REQUEST_FLAGS: u32 = FULL_PATH | ATTRIBUTES;
const MAX_PACKET: usize = 20 * 1024 * 1024;
const EXCLUDED: u32 = 0x6; // HIDDEN | SYSTEM
const REPARSE: u32 = 0x400;

#[derive(Default)]
struct Reply {
    packet: Option<Vec<u8>>,
    invalid: bool,
}

unsafe extern "system" fn reply_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_COPYDATA && l.0 != 0 {
        let state = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Reply;
        let data = &*(l.0 as *const COPYDATASTRUCT);
        if !state.is_null() && data.dwData == REPLY_ID {
            // COPYDATA memory expires on return. Copy only; never block the
            // Everything process while filtering or waiting for our UI queue.
            if data.cbData as usize > MAX_PACKET || data.cbData < 20 || data.lpData.is_null() {
                (*state).invalid = true;
            } else {
                (*state).packet = Some(
                    std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize)
                        .to_vec(),
                );
            }
            return LRESULT(1);
        }
    }
    DefWindowProcW(h, msg, w, l)
}

struct Client {
    server: HWND,
    window: HWND,
    reply: Box<Reply>,
    request_flags: u32,
}

impl Drop for Client {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.window, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.window);
        }
    }
}

unsafe fn send(server: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<usize> {
    let mut result = 0;
    (SendMessageTimeoutW(server, msg, w, l, SMTO_ABORTIFHUNG, 200, Some(&mut result)).0 != 0)
        .then_some(result)
}

impl Client {
    unsafe fn new(drive: u8) -> Option<Self> {
        let server = FindWindowW(w!("EVERYTHING_TASKBAR_NOTIFICATION"), None).ok()?;
        // IPC readiness and drive coverage. Do not cause Everything itself to
        // fetch unindexed attributes for every approximate regex candidate.
        // Official everything_ipc.h: 400 takes a zero-based drive index
        // (0=A:, 2=C:); 411 takes FILE_INFO_ATTRIBUTES=6, not request bit 0x100.
        for (code, argument) in [(401, 0), (400, drive as isize)] {
            if send(server, WM_USER, WPARAM(code), LPARAM(argument))? == 0 {
                return None;
            }
        }
        let flags = if send(server, WM_USER, WPARAM(411), LPARAM(6)) == Some(1) {
            REQUEST_FLAGS
        } else {
            FULL_PATH
        };
        Self::connect(server, flags)
    }

    unsafe fn connect(server: HWND, request_flags: u32) -> Option<Self> {
        static REGISTERED: OnceLock<bool> = OnceLock::new();
        let instance = GetModuleHandleW(None).ok()?;
        let class = w!("RustExplorer.EverythingReply");
        if !*REGISTERED.get_or_init(|| {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(reply_proc),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            }) != 0
        }) {
            return None;
        }
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )
        .ok()?;
        let mut reply = Box::<Reply>::default();
        SetWindowLongPtrW(window, GWLP_USERDATA, (&mut *reply as *mut Reply) as isize);
        Some(Self {
            server,
            window,
            reply,
            request_flags,
        })
    }

    unsafe fn page(&mut self, query: &str, offset: u32, output: &Output) -> Option<Vec<u8>> {
        self.reply.packet = None;
        self.reply.invalid = false;
        // Packed QUERY2: seven DWORDs, then a UTF-16 string. HWND is explicitly
        // a 32-bit protocol value even when both applications are 64-bit.
        let mut request = Vec::new();
        for value in [
            self.window.0 as usize as u32,
            REPLY_ID as u32,
            0x1c, // MATCHPATH | REGEX | MATCHDIACRITICS
            offset,
            PAGE_SIZE,
            self.request_flags,
            1, // NAME_ASCENDING: supported without an optional fast-sort index
        ] {
            request.extend_from_slice(&value.to_le_bytes());
        }
        for c in query.encode_utf16().chain(Some(0)) {
            request.extend_from_slice(&c.to_le_bytes());
        }
        let data = COPYDATASTRUCT {
            dwData: 18, // EVERYTHING_IPC_COPYDATA_QUERY2W
            cbData: request.len().try_into().ok()?,
            lpData: request.as_ptr() as _,
        };
        if output.cancelled()
            || send(
                self.server,
                WM_COPYDATA,
                WPARAM(self.window.0 as usize),
                LPARAM((&data as *const COPYDATASTRUCT) as isize),
            )? == 0
        {
            return None;
        }
        let start = Instant::now();
        loop {
            // PeekMessage also dispatches inbound sent WM_COPYDATA messages.
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, Some(self.window), 0, 0, PM_REMOVE).as_bool() {
                let _ = DispatchMessageW(&msg);
            }
            if self.reply.invalid || output.cancelled() {
                return None;
            }
            if let Some(packet) = self.reply.packet.take() {
                return Some(packet);
            }
            if start.elapsed() >= Duration::from_secs(2) {
                return None;
            }
            // Event-based wait, with a short cancellation bound; no busy loop.
            MsgWaitForMultipleObjectsEx(None, 20, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }
}

fn dword(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

struct Page {
    total: u32,
    count: u32,
    items: Vec<(PathBuf, Option<u32>)>,
}

fn parse(data: &[u8], expected_offset: u32, request_flags: u32) -> Option<Page> {
    let total = dword(data, 0)?;
    let count = dword(data, 4)?;
    if ![FULL_PATH, REQUEST_FLAGS].contains(&request_flags)
        || count > PAGE_SIZE
        || dword(data, 8)? != expected_offset
        || dword(data, 12)? != request_flags
        || dword(data, 16)? != 1
        || expected_offset.checked_add(count)? > total
        || (count == 0 && expected_offset < total)
    {
        return None;
    }
    let table_end = 20 + count as usize * 8;
    data.get(..table_end)?;
    let mut items = Vec::with_capacity(count as usize);
    for i in 0..count as usize {
        let offset = dword(data, 20 + i * 8 + 4)? as usize;
        if offset < table_end {
            return None;
        }
        let len = dword(data, offset)? as usize;
        let start = offset.checked_add(4)?;
        let end = start.checked_add(len.checked_mul(2)?)?;
        let bytes = data.get(start..end)?;
        if data.get(end..end.checked_add(2)?)? != [0, 0] {
            return None;
        }
        let wide = bytes
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect::<Vec<_>>();
        if wide.contains(&0) {
            return None;
        }
        let attr = if request_flags & ATTRIBUTES != 0 {
            Some(dword(data, end.checked_add(2)?)?)
        } else {
            None
        };
        items.push((PathBuf::from(OsString::from_wide(&wide)), attr));
    }
    Some(Page {
        total,
        count,
        items,
    })
}

fn escape_regex(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\.^$|?*+()[]{}".contains(c) {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

// A conservative candidate filter: only use characters whose lowercase
// preimages are known. Everything's regex folding need not agree with Rust's
// Unicode lowercase operation. Explicit alternatives also handle U+0130 (whose
// lowercase expands to "i" plus a combining dot) and the Kelvin sign.
// Unknown scripts split the filter into fragments; exact matching is always
// performed locally. Common Russian and English searches use the full needle.
fn candidate_regex(needle: &str) -> String {
    let mut best = (0, String::new());
    let mut run = (0, String::new());
    for c in needle.chars().chain(Some('\0')) {
        let fragment = match c {
            'i' => Some("[iIİ]".to_owned()),
            'k' => Some("[kKK]".to_owned()),
            'a'..='z' | 'а'..='я' | 'ё' => {
                Some(format!("[{}{}]", c, c.to_uppercase().next().unwrap_or(c)))
            }
            c if c.is_ascii() && c != '\0' => Some(escape_regex(&c.to_string())),
            _ => None,
        };
        if let Some(fragment) = fragment {
            run.0 += 1;
            run.1.push_str(&fragment);
        } else {
            if run.0 > best.0 {
                best = std::mem::take(&mut run);
            } else {
                run = (0, String::new());
            }
        }
    }
    best.1
}

// Check ancestors once per directory, bounded independently of result count.
// An explicit root may itself be hidden/system, just as in the scanner.
unsafe fn visible_parent(
    parent: &Path,
    root: &str,
    cache: &mut HashMap<PathBuf, bool>,
    output: &Output,
) -> bool {
    let mut pending = Vec::new();
    let mut next = Some(parent);
    let mut visible = false;
    while let Some(path) = next {
        if output.cancelled() {
            return false;
        }
        if path.to_string_lossy().trim_end_matches('\\').to_lowercase() == root {
            visible = true;
            break;
        }
        if let Some(&value) = cache.get(path) {
            visible = value;
            break;
        }
        let attr = GetFileAttributesW(PCWSTR(wide_path(path).as_ptr()));
        pending.push(path.to_path_buf());
        if attr == u32::MAX || attr & (EXCLUDED | REPARSE) != 0 {
            break;
        }
        next = path.parent();
    }
    if cache.len() + pending.len() > 4096 {
        cache.clear();
    }
    for path in pending {
        if cache.len() < 4096 {
            cache.insert(path, visible);
        }
    }
    visible
}

/// false means no indexed results were delivered: safely use the scanner.
/// Once a page has been delivered, IPC failures are explicitly marked partial.
pub(super) fn search(root: &Path, needle: &str, output: &Output) -> bool {
    unsafe {
        let root_text = root.to_string_lossy().replace('/', "\\");
        let bytes = root_text.as_bytes();
        // NTFS drive IPC is a coverage check we can make without assumptions
        // about Everything folder indexes, UNC providers, or shell namespaces.
        if bytes.len() < 3
            || !bytes[0].is_ascii_alphabetic()
            || bytes[1..3] != *b":\\"
            || root_text.contains('\0')
            // The index stores long, normalized paths. Ambiguous aliases and
            // dot segments require filesystem traversal to preserve scope.
            || root_text.contains('~')
            || root.components().any(|part| matches!(
                part,
                std::path::Component::ParentDir | std::path::Component::CurDir
            ))
        {
            return false;
        }
        // A junction in an explicitly chosen scope is traversed by the scanner;
        // Everything may only know its target under a different path.
        for ancestor in root.ancestors() {
            if output.cancelled() {
                return true;
            }
            let attr = GetFileAttributesW(PCWSTR(wide_path(ancestor).as_ptr()));
            if attr == u32::MAX || attr & REPARSE != 0 {
                return false;
            }
        }
        let Some(mut client) = Client::new(bytes[0].to_ascii_uppercase() - b'A') else {
            return false;
        };
        let root_key = root_text.trim_end_matches('\\').to_lowercase();
        let prefix = format!("{}\\", root_text.trim_end_matches('\\'));
        // REGEX bypasses Everything's query-language parsing: quotes, spaces,
        // operators, and interior '*' remain literal, as in the old scanner.
        // Apply the exact lowercase/contains operation locally after using a
        // conservative filename fragment to narrow indexed candidates.
        let query = format!(
            "(?s)^{}(?:.*\\\\)?[^\\\\]*{}[^\\\\]*$",
            escape_regex(&prefix),
            candidate_regex(needle),
        );
        let prefix_key = prefix.to_lowercase();
        let mut cache = HashMap::new();
        let mut offset = 0;
        let mut delivered = false;
        loop {
            if output.cancelled() {
                return true;
            }
            let page = client
                .page(&query, offset, output)
                .and_then(|data| parse(&data, offset, client.request_flags));
            let Some(page) = page else {
                if delivered {
                    output.state.fetch_or(INCOMPLETE, Ordering::Relaxed);
                }
                return delivered || output.cancelled();
            };
            output.state.fetch_or(EVERYTHING, Ordering::Relaxed);
            for (path, _) in page.items {
                if output.cancelled() {
                    return true;
                }
                // Enforce scope independently of the IPC query, including the
                // separator boundary (C:\foo must never admit C:\foobar).
                if !path
                    .to_string_lossy()
                    .to_lowercase()
                    .starts_with(&prefix_key)
                {
                    continue;
                }
                let Some(name) = path.file_name() else {
                    continue;
                };
                if !name.to_string_lossy().to_lowercase().contains(needle) {
                    continue;
                }
                if output.cancelled() {
                    return true;
                }
                let Some(parent) = path.parent() else {
                    continue;
                };
                if visible_parent(parent, &root_key, &mut cache, output) {
                    // Only exact, visible filename/scope matches reach the disk.
                    // Never deliver stale attributes, sizes, dates or deleted
                    // paths from Everything's independently maintained index.
                    let Some(hit) = Hit::read(path) else {
                        continue;
                    };
                    if hit.attributes & EXCLUDED != 0 {
                        continue;
                    }
                    if !output.send(hit) {
                        return true;
                    }
                    delivered = true;
                }
            }
            offset += page.count;
            if offset >= page.total {
                return true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, AtomicU8},
        mpsc::sync_channel,
        Arc,
    };

    fn packet(path: &str, attr: u32) -> Vec<u8> {
        let wide = path.encode_utf16().collect::<Vec<_>>();
        let mut data = Vec::new();
        for value in [1u32, 1, 0, REQUEST_FLAGS, 1, 0, 28, wide.len() as u32] {
            data.extend_from_slice(&value.to_le_bytes());
        }
        for c in wide.into_iter().chain(Some(0)) {
            data.extend_from_slice(&c.to_le_bytes());
        }
        data.extend_from_slice(&attr.to_le_bytes());
        data
    }

    #[test]
    fn parses_packed_unaligned_utf16_and_attributes() {
        // An odd UTF-16 length puts the attributes at an unaligned byte offset.
        let data = packet("C:\\тест\\a.txt", 0x22);
        let page = parse(&data, 0, REQUEST_FLAGS).unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.count, 1);
        assert_eq!(
            page.items,
            vec![(PathBuf::from("C:\\тест\\a.txt"), Some(0x22))]
        );
        for end in 0..data.len() {
            assert!(
                parse(&data[..end], 0, REQUEST_FLAGS).is_none(),
                "truncation at {end}"
            );
        }
    }

    #[test]
    fn parses_names_only_without_requesting_unindexed_attributes() {
        let mut data = packet("C:\\тест\\a.txt", 0x22);
        data[12..16].copy_from_slice(&FULL_PATH.to_le_bytes());
        data.truncate(data.len() - 4);
        let page = parse(&data, 0, FULL_PATH).unwrap();
        assert_eq!(page.items, vec![(PathBuf::from("C:\\тест\\a.txt"), None)]);
        assert!(parse(&data, 0, REQUEST_FLAGS).is_none());
        for end in 0..data.len() {
            assert!(
                parse(&data[..end], 0, FULL_PATH).is_none(),
                "truncation at {end}"
            );
        }
    }

    #[test]
    fn rejects_bad_offsets_flags_counts_and_terminators() {
        let original = packet("C:\\a", 0x20);
        for (at, value) in [
            (4, PAGE_SIZE + 1),
            (8, 1),
            (12, 4),
            (16, 3),
            (24, 0),
            (28, u32::MAX),
        ] {
            let mut data = original.clone();
            data[at..at + 4].copy_from_slice(&value.to_le_bytes());
            assert!(parse(&data, 0, REQUEST_FLAGS).is_none(), "field at {at}");
        }
        let mut data = original;
        let terminator = data.len() - 6;
        data[terminator] = 1;
        assert!(parse(&data, 0, REQUEST_FLAGS).is_none());
    }

    #[test]
    fn query_fragments_keep_russian_spaces_and_operators_literal() {
        assert_eq!(candidate_regex("тест"), "[тТ][еЕ][сС][тТ]");
        assert_eq!(candidate_regex("a b|c*"), "[aA] [bB]\\|[cC]\\*");
        assert_eq!(candidate_regex("ik"), "[iIİ][kKK]");
        assert_eq!(candidate_regex("東京"), "");
        assert_eq!(escape_regex("C:\\a [b]\\"), "C:\\\\a \\[b\\]\\\\");
    }

    #[test]
    fn full_result_queue_cancels_without_a_receiver_drain() {
        let (tx, _rx) = sync_channel(1);
        let hit = Hit {
            path: PathBuf::from("first"),
            name: "first".to_owned(),
            is_dir: false,
            attributes: 0,
            size: 0,
            modified: 0,
        };
        tx.send(hit.clone()).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let output = Output {
            tx,
            stop: stop.clone(),
            state: Arc::new(AtomicU8::new(0)),
        };
        let (finished_tx, finished_rx) = sync_channel(1);
        let worker = std::thread::spawn(move || {
            finished_tx.send(output.send(hit)).unwrap();
        });
        stop.store(true, Ordering::Relaxed);
        worker.thread().unpark();
        assert!(!finished_rx.recv_timeout(Duration::from_secs(1)).unwrap());
        worker.join().unwrap();
    }

    /// Run explicitly on the normal desktop where the existing Everything IPC
    /// window lives. Does not show, launch, reconfigure, or rebuild Everything.
    /// RUSTEXPLORER_EVERYTHING_TEST_ROOT can select another indexed NTFS folder.
    #[test]
    #[ignore = "requires an already-running Everything with a loaded NTFS index on this desktop"]
    fn live_everything_read_only_ipc() {
        let root = std::env::var("RUSTEXPLORER_EVERYTHING_TEST_ROOT")
            .unwrap_or_else(|_| "C:\\Windows".to_owned());
        let prefix = format!("{}\\", root.trim_end_matches('\\'));
        let query = format!("(?s)^{}.+$", escape_regex(&prefix));
        let (tx, _rx) = sync_channel(1);
        let output = Output {
            tx,
            stop: Arc::new(AtomicBool::new(false)),
            state: Arc::new(AtomicU8::new(0)),
        };
        unsafe {
            let drive = root.as_bytes()[0].to_ascii_uppercase() - b'A';
            let endpoint = FindWindowW(w!("EVERYTHING_TASKBAR_NOTIFICATION"), None)
                .expect("Everything default endpoint must be on this desktop");
            let loaded = send(endpoint, WM_USER, WPARAM(401), LPARAM(0));
            let indexed = send(endpoint, WM_USER, WPARAM(400), LPARAM(drive as isize));
            let attributes = send(endpoint, WM_USER, WPARAM(411), LPARAM(6));
            eprintln!(
                "Everything readiness: DBLoaded={loaded:?}, driveIndexed={indexed:?}, attributesIndexed={attributes:?}"
            );
            assert_eq!(loaded, Some(1), "Everything database is not ready");
            assert_eq!(indexed, Some(1), "test scope's NTFS drive is not indexed");
            let mut client = Client::new(drive).expect("production accepts ready filename index");
            assert_eq!(
                client.request_flags,
                if attributes == Some(1) {
                    REQUEST_FLAGS
                } else {
                    FULL_PATH
                }
            );
            let data = client
                .page(&query, 0, &output)
                .expect("Unicode QUERY2 reply");
            let page = parse(&data, 0, client.request_flags)
                .expect("valid packed full-path/optional-attribute response");
            assert!(page.total > 0, "choose a nonempty indexed test scope");
            assert!(!page.items.is_empty());
            assert!(page.items.iter().all(|(path, _)| {
                path.to_string_lossy()
                    .to_lowercase()
                    .starts_with(&prefix.to_lowercase())
            }));
            // A second request checks offset paging, without enumerating or
            // retaining the whole indexed result set.
            if page.total > page.count {
                let data = client
                    .page(&query, page.count, &output)
                    .expect("second page");
                let next = parse(&data, page.count, client.request_flags)
                    .expect("correct second-page offset");
                assert!(next.count > 0);
            }
            eprintln!(
                "Everything IPC: {} indexed matches, first page {}",
                page.total, page.count
            );
            // Exercise the full production backend and its exact filename
            // matcher too. A deliberately absent name keeps this probe bounded
            // without depending on a shell view or filling its result queue.
            assert!(
                search(
                    Path::new(&root),
                    "rustexplorer-ipc-probe-no-such-file-19b76ca3",
                    &output,
                ),
                "production search must use the ready filename index"
            );
            assert_ne!(output.state.load(Ordering::Relaxed) & EVERYTHING, 0);
            assert_eq!(output.state.load(Ordering::Relaxed) & INCOMPLETE, 0);
        }
    }

    /// Read-only, no shell view: compare the current Win32 fallback with the
    /// production indexed backend on a fixed scope/query. Run in release mode
    /// on the desktop that owns the already-running Everything IPC endpoint.
    #[test]
    #[ignore = "read-only C:\\Windows benchmark; requires running Everything; scanner cancels after 15 seconds"]
    fn benchmark_everything_vs_scanner_notepad() {
        use std::{collections::BTreeSet, sync::mpsc::RecvTimeoutError};

        struct Measurement {
            first: Option<Duration>,
            elapsed: Duration,
            results: BTreeSet<PathBuf>,
            cancelled: bool,
        }

        fn measure(indexed: bool) -> Measurement {
            let (tx, rx) = sync_channel(256);
            let stop = Arc::new(AtomicBool::new(false));
            let state = Arc::new(AtomicU8::new(0));
            let output = Output {
                tx,
                stop: stop.clone(),
                state: state.clone(),
            };
            let started = Instant::now();
            let worker =
                std::thread::spawn(move || {
                    if indexed {
                        assert!(search(Path::new("C:\\Windows"), "notepad", &output),
                        "production index unavailable; benchmark must not silently use fallback");
                    } else {
                        super::super::scanner::search(Path::new("C:\\Windows"), "notepad", &output);
                    }
                });
            let mut first = None;
            let mut results = BTreeSet::new();
            let mut cancelled = false;
            loop {
                if started.elapsed() >= Duration::from_secs(15) && !cancelled {
                    cancelled = true;
                    stop.store(true, Ordering::Relaxed);
                    worker.thread().unpark();
                }
                match rx.recv_timeout(Duration::from_millis(20)) {
                    Ok(hit) => {
                        first.get_or_insert_with(|| started.elapsed());
                        results.insert(hit.path);
                        worker.thread().unpark();
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => {
                        // A synchronous filesystem call cannot be preempted by
                        // the cancellation flag. Do not wait without a bound if
                        // a provider stalls; report this test as a failure.
                        assert!(
                            started.elapsed() < Duration::from_secs(18),
                            "backend did not stop within 3 seconds of cancellation"
                        );
                    }
                }
            }
            worker.join().unwrap();
            if indexed {
                assert_ne!(state.load(Ordering::Relaxed) & EVERYTHING, 0);
                assert_eq!(state.load(Ordering::Relaxed) & INCOMPLETE, 0);
            }
            Measurement {
                first,
                elapsed: started.elapsed(),
                results,
                cancelled,
            }
        }

        // Index first: the scanner must not warm this scope's filesystem cache
        // before the indexed measurement. These remain single-run wall-clock
        // observations, not a controlled cold-cache benchmark or CPU metrics.
        let indexed = measure(true);
        let scanned = measure(false);
        for (label, result) in [("Everything", &indexed), ("Win32 scanner", &scanned)] {
            eprintln!("{label}: scope=C:\\Windows needle=notepad first={:?} total={:?} count={} cancelled={}",
                result.first, result.elapsed, result.results.len(), result.cancelled);
        }
        let index_only = indexed
            .results
            .difference(&scanned.results)
            .collect::<Vec<_>>();
        let scanner_only = scanned
            .results
            .difference(&indexed.results)
            .collect::<Vec<_>>();
        eprintln!("Set differences: index_only={} scanner_only={}; scanner_complete={}. Index exclusions/freshness and concurrent filesystem changes may affect results.",
            index_only.len(), scanner_only.len(), !scanned.cancelled);
        for (label, paths) in [("index_only", index_only), ("scanner_only", scanner_only)] {
            for path in paths.iter().take(10) {
                eprintln!("  {label}: {}", path.display());
            }
        }
        if !scanned.cancelled && indexed.elapsed.as_nanos() != 0 {
            eprintln!("Observed elapsed speedup: {:.2}x (single run, includes IPC/worker overhead, excludes UI rendering)",
                scanned.elapsed.as_secs_f64() / indexed.elapsed.as_secs_f64());
        }
        // Intentional: report differences, do not assert index completeness.
    }
}
