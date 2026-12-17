//! On-demand scope indexes. Notifications are armed before enumeration and kept
//! alive with the published index. No disk snapshot is trusted across processes:
//! without a persisted filesystem journal cursor it cannot prove freshness.
use super::{wide_path, Hit, Output, INCOMPLETE, INDEX, INDEXING, SCANNER};
use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{
        atomic::Ordering,
        mpsc::{sync_channel, SyncSender},
        Mutex, OnceLock, TryLockError,
    },
    time::Duration,
};
use windows::{
    core::PCWSTR,
    Win32::Storage::FileSystem::{
        GetFileAttributesW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    },
};

// Raw kernel32 declarations avoid requiring additional windows crate features.
// Boxed OVERLAPPED/buffer addresses stay stable when ownership crosses threads.
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(
        path: *const u16,
        access: u32,
        share: u32,
        security: *const u8,
        disposition: u32,
        flags: u32,
        template: isize,
    ) -> isize;
    fn CreateEventW(security: *const u8, manual: i32, initial: i32, name: *const u16) -> isize;
    fn ReadDirectoryChangesW(
        handle: isize,
        buffer: *mut u8,
        len: u32,
        subtree: i32,
        filter: u32,
        returned: *mut u32,
        overlapped: *mut Overlapped,
        completion: usize,
    ) -> i32;
    fn CancelIoEx(handle: isize, overlapped: *mut Overlapped) -> i32;
    fn GetOverlappedResult(
        handle: isize,
        overlapped: *mut Overlapped,
        bytes: *mut u32,
        wait: i32,
    ) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn ResetEvent(event: isize) -> i32;
    fn GetFileInformationByHandle(handle: isize, info: *mut FileInfo) -> i32;
    fn WaitForSingleObject(handle: isize, timeout: u32) -> u32;
    fn CompareStringOrdinal(
        a: *const u16,
        a_len: i32,
        b: *const u16,
        b_len: i32,
        ignore_case: i32,
    ) -> i32;
}

const MAX_SCOPES: usize = 4;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 100_000;
// File/directory names, attributes and security (access changes). Windows buffers
// changes until the next query; the notification armer does not poll or scan.
const FILTER: u32 = 0x1 | 0x2 | 0x4 | 0x100;
static CACHE: Mutex<Vec<Scope>> = Mutex::new(Vec::new());

#[repr(C)]
struct Overlapped {
    internal: usize,
    high: usize,
    offsets: [u32; 2],
    event: isize,
}
#[repr(C)]
#[derive(Default)]
struct FileInfo {
    attr: u32,
    times: [u32; 6],
    volume: u32,
    size: [u32; 2],
    links: u32,
    index: [u32; 2],
}
struct WatchedIo {
    handle: isize,
    filter: u32,
    io: Box<Overlapped>,
    // DWORD alignment is required by ReadDirectoryChangesW. Keeping this below
    // 64 KiB also supports providers imposing the network notification limit.
    buffer: Box<[u32; 8192]>,
    pending: bool,
}
impl WatchedIo {
    fn arm(&mut self) -> bool {
        unsafe {
            if ResetEvent(self.io.event) == 0 {
                return false;
            }
            self.io.internal = 0;
            self.io.high = 0;
            self.io.offsets = [0; 2];
            self.pending = ReadDirectoryChangesW(
                self.handle,
                self.buffer.as_mut_ptr().cast(),
                std::mem::size_of_val(&*self.buffer) as u32,
                1,
                self.filter,
                std::ptr::null_mut(),
                &mut *self.io,
                0,
            ) != 0;
            self.pending
        }
    }
}

struct Arm {
    watch: WatchedIo,
    reply: SyncSender<WatchedIo>,
}

fn arm_notification(watch: WatchedIo) -> Option<WatchedIo> {
    // Windows cancels pending asynchronous I/O when its issuing thread exits.
    // Search workers are short-lived, so issue every ReadDirectoryChangesW on
    // this persistent thread. It blocks on requests when idle, with no timer.
    // Move ownership, not raw pointers: boxed buffers/OVERLAPPED stay stable,
    // and an abandoned request still cancels its I/O before freeing anything.
    static ARMER: OnceLock<Option<SyncSender<Arm>>> = OnceLock::new();
    let armer = ARMER
        .get_or_init(|| {
            let (tx, rx) = sync_channel::<Arm>(8);
            std::thread::Builder::new()
                .name("search notifications".to_owned())
                .spawn(move || {
                    while let Ok(Arm { mut watch, reply }) = rx.recv() {
                        watch.arm();
                        let _ = reply.send(watch);
                    }
                })
                .ok()?;
            Some(tx)
        })
        .as_ref()?;
    let (reply, rx) = sync_channel(1);
    armer.send(Arm { watch, reply }).ok()?;
    rx.recv().ok()
}

struct Watch {
    inner: Option<WatchedIo>,
    dirty: bool,
}
impl Watch {
    fn new(path: &Path, filter: u32) -> Option<Self> {
        unsafe {
            let handle = CreateFileW(
                wide_path(path).as_ptr(),
                1,
                7,
                std::ptr::null(),
                3,
                0x42000000,
                0,
            );
            if handle == -1 {
                return None;
            }
            let event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
            if event == 0 {
                CloseHandle(handle);
                return None;
            }
            let mut watch = Self {
                inner: Some(WatchedIo {
                    handle,
                    filter,
                    io: Box::new(Overlapped {
                        internal: 0,
                        high: 0,
                        offsets: [0; 2],
                        event,
                    }),
                    buffer: Box::new([0; 8192]),
                    pending: false,
                }),
                dirty: false,
            };
            watch.arm().then_some(watch)
        }
    }

    fn arm(&mut self) -> bool {
        self.inner = self.inner.take().and_then(arm_notification);
        self.inner.as_ref().is_some_and(|watch| watch.pending)
    }

    fn clean(&mut self, relative: &[u16]) -> bool {
        if self.dirty {
            return false;
        }
        // Changes outside the scope are drained and the same directory handle
        // is rearmed. Windows retains events between requests on that handle.
        // Overflow, malformed data, errors or sustained churn invalidate the
        // scope conservatively instead of trusting a possibly partial history.
        for _ in 0..16 {
            let Some(watch) = self.inner.as_mut() else {
                break;
            };
            match unsafe { WaitForSingleObject(watch.io.event, 0) } {
                258 => return true,
                0 => {}
                _ => break,
            }
            let mut bytes = 0;
            let success =
                unsafe { GetOverlappedResult(watch.handle, &mut *watch.io, &mut bytes, 0) != 0 };
            watch.pending = false;
            if !success || bytes == 0 || bytes as usize > std::mem::size_of_val(&*watch.buffer) {
                break;
            }
            let data = unsafe {
                std::slice::from_raw_parts(watch.buffer.as_ptr().cast::<u8>(), bytes as usize)
            };
            if changes_affect_scope(data, relative) || !self.arm() {
                break;
            }
        }
        self.dirty = true;
        false
    }
}

fn changes_affect_scope(data: &[u8], relative: &[u16]) -> bool {
    let mut offset = 0;
    loop {
        let Some(header) = data.get(offset..offset + 12) else {
            return true;
        };
        let next = u32::from_le_bytes(header[0..4].try_into().unwrap()) as usize;
        let action = u32::from_le_bytes(header[4..8].try_into().unwrap());
        let length = u32::from_le_bytes(header[8..12].try_into().unwrap()) as usize;
        if !(1..=5).contains(&action) || length == 0 || length % 2 != 0 {
            return true;
        }
        let Some(name) = data.get(offset + 12..offset + 12 + length) else {
            return true;
        };
        let name: Vec<u16> = name
            .chunks_exact(2)
            .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
            .collect();
        let common = name.len().min(relative.len());
        let same_prefix = common == 0
            || unsafe {
                CompareStringOrdinal(
                    name.as_ptr(),
                    common as i32,
                    relative.as_ptr(),
                    common as i32,
                    1,
                ) == 2
            };
        if same_prefix
            && (name.len() == relative.len()
                || name.get(common) == Some(&92)
                || relative.get(common) == Some(&92)
                || relative.is_empty())
        {
            return true;
        }
        if next == 0 {
            return false;
        }
        if next % 4 != 0 || next < 12 + length || next > data.len() - offset {
            return true;
        }
        offset += next;
    }
}
impl Drop for WatchedIo {
    fn drop(&mut self) {
        unsafe {
            if self.pending {
                CancelIoEx(self.handle, &mut *self.io);
                let mut bytes = 0;
                GetOverlappedResult(self.handle, &mut *self.io, &mut bytes, 1);
            }
            CloseHandle(self.io.event);
            CloseHandle(self.handle);
        }
    }
}

struct Entry {
    // Immutable, tightly sized buffers avoid retaining Vec/String capacity for
    // every indexed row. The folded name is computed once during enumeration,
    // so warm filtering allocates only for actual matching results.
    relative: Box<Path>,
    lower_name: Box<str>,
}
struct Scope {
    root: PathBuf,
    policy: [bool; 3],
    watch: Watch,
    watched_relative: Vec<u16>,
    identity: (u32, [u32; 2], u32),
    // Paths are revalidated without retaining directory handles: an open
    // descendant can prevent renaming its ancestors, even with SHARE_DELETE.
    ancestors: Vec<(PathBuf, (u32, [u32; 2], u32))>,
    entries: Vec<Entry>,
}
impl Scope {
    fn new(root: PathBuf) -> Option<Self> {
        Self::with_filter(root, FILTER)
    }

    fn with_filter(root: PathBuf, filter: u32) -> Option<Self> {
        // Watch the drive/share root and filter notification paths. It cannot
        // be renamed through this path, so no movable ancestor is held open.
        let anchor = root.ancestors().last()?;
        let watch = Watch::new(anchor, filter)?;
        let watched_relative = root
            .strip_prefix(anchor)
            .ok()?
            .as_os_str()
            .encode_wide()
            .collect();
        let root_identity = path_identity(&root)?;
        let mut ancestors = Vec::new();
        for path in root.ancestors().skip(1) {
            if !path.as_os_str().is_empty() {
                let identity = path_identity(path)?;
                ancestors.push((path.to_path_buf(), identity));
            }
        }
        Some(Self {
            root,
            policy: [false; 3],
            watch,
            watched_relative,
            identity: root_identity,
            ancestors,
            entries: Vec::new(),
        })
    }

    fn clean(&mut self) -> bool {
        self.watch.clean(&self.watched_relative)
            && path_identity(&self.root) == Some(self.identity)
            && self
                .ancestors
                .iter()
                .all(|(path, original)| path_identity(path).as_ref() == Some(original))
            && attributes(&self.root).is_some_and(|a| a & FILE_ATTRIBUTE_DIRECTORY.0 != 0)
            && self.watch.clean(&self.watched_relative)
    }
}

/// Folder views share the tested drive-root notification machinery, including
/// ancestor rename filtering and cancellation-safe OVERLAPPED ownership.
pub(crate) struct FolderWatch(Scope);

impl FolderWatch {
    pub(crate) fn new(root: &Path) -> Option<Self> {
        let root = std::fs::canonicalize(root).ok()?;
        Scope::with_filter(root, FILTER | 0x8 | 0x10).map(Self)
    }

    pub(crate) fn clean(&mut self) -> bool {
        self.0.watch.clean(&self.0.watched_relative)
    }

    pub(crate) fn event(&self) -> Option<isize> {
        self.0.watch.inner.as_ref().map(|watch| watch.io.event)
    }
}

fn identity(handle: isize) -> Option<(u32, [u32; 2], u32)> {
    let mut info = FileInfo::default();
    (unsafe { GetFileInformationByHandle(handle, &mut info) } != 0).then_some((
        info.volume,
        info.index,
        info.attr,
    ))
}

fn path_identity(path: &Path) -> Option<(u32, [u32; 2], u32)> {
    unsafe {
        let handle = CreateFileW(
            wide_path(path).as_ptr(),
            0,
            7,
            std::ptr::null(),
            3,
            0x02000000,
            0,
        );
        if handle == -1 {
            return None;
        }
        let value = identity(handle);
        CloseHandle(handle);
        value
    }
}

fn attributes(path: &Path) -> Option<u32> {
    let value = unsafe { GetFileAttributesW(PCWSTR(wide_path(path).as_ptr())) };
    (value != u32::MAX).then_some(value)
}

/// Returns false only before delivering anything, when watching is unsupported.
/// The caller may then use Everything or the direct scanner without duplicates.
pub(super) fn search(root: &Path, needle: &str, output: &Output) -> bool {
    // Resolve relative/extended aliases once. Each scope has its own watcher and
    // entries; no string-prefix matching can leak sibling results.
    let display = if root.is_absolute() {
        root.to_path_buf()
    } else {
        let Ok(current) = std::env::current_dir() else {
            return false;
        };
        current.join(root)
    };
    let Ok(root) = std::fs::canonicalize(root) else {
        return false;
    };
    let mut cache = loop {
        if output.cancelled() {
            return true;
        }
        match CACHE.try_lock() {
            Ok(guard) => break guard,
            Err(TryLockError::Poisoned(error)) => {
                let mut guard = error.into_inner();
                guard.clear();
                break guard;
            }
            Err(TryLockError::WouldBlock) => std::thread::park_timeout(Duration::from_millis(10)),
        }
    };
    let mut owned = Vec::new();
    if let Some(position) = cache.iter().position(|scope| scope.root == root) {
        owned.push(cache.remove(position));
    }
    drop(cache);
    // Never hold the shared cache mutex across enumeration or a full result
    // channel: another tab must be able to search/cancel independently.
    let supported = search_cached(&mut owned, &root, display, needle, output);
    if let Some(scope) = owned.pop() {
        let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
        cache.retain(|old| old.root != scope.root);
        if cache.len() >= MAX_SCOPES {
            cache.remove(0);
        }
        cache.push(scope);
    }
    supported
}

fn search_cached(
    cache: &mut Vec<Scope>,
    root: &Path,
    display: PathBuf,
    needle: &str,
    output: &Output,
) -> bool {
    use crate::options::Key;
    let policy = [
        Key::ShowHidden,
        Key::ShowProtected,
        Key::SearchSystemFolders,
    ]
    .map(|key| output.settings.enabled(key));
    if let Some(position) = cache.iter().position(|scope| scope.root == root) {
        let mut scope = cache.remove(position);
        if scope.policy == policy && scope.clean() {
            output.state.fetch_or(INDEX, Ordering::Relaxed);
            let root_key = display
                .to_string_lossy()
                .trim_end_matches('\\')
                .to_lowercase();
            let mut parents = std::collections::HashMap::new();
            for entry in &scope.entries {
                if output.cancelled() {
                    break;
                }
                if entry.lower_name.contains(needle) {
                    // Match-time metadata rejects disappeared/hidden entries.
                    // Parent-attribute changes also signal the subtree watcher.
                    if let Some(hit) = Hit::read(display.join(&entry.relative)) {
                        if output.settings.accepts(hit.attributes)
                            && hit
                                .path
                                .parent()
                                .is_some_and(|p| output.visible_parent(p, &root_key, &mut parents))
                            && !output.send(hit)
                        {
                            break;
                        }
                    }
                }
            }
            if scope.clean() {
                cache.push(scope);
            } else {
                output.state.fetch_or(INCOMPLETE, Ordering::Relaxed);
            }
            return true;
        }
        // Discard dirty handles and rearm before the first enumeration.
    }
    let Some(mut scope) = Scope::new(root.to_path_buf()) else {
        return false;
    };
    scope.policy = policy;
    output.state.fetch_or(INDEX | INDEXING, Ordering::Relaxed);
    let complete = build(&mut scope, &display, needle, output);
    output.state.fetch_and(!INDEXING, Ordering::Relaxed);
    if complete && !output.cancelled() && scope.clean() {
        if cache.len() == MAX_SCOPES {
            cache.remove(0);
        }
        cache.push(scope);
    } else if !scope.clean() {
        // A change while streaming cannot be retried without duplicating rows.
        output.state.fetch_or(INCOMPLETE, Ordering::Relaxed);
    }
    true
}

/// A single scanner pass both returns matches and constructs the index. A scope
/// exceeding the memory budget finishes scanning without publishing a partial
/// index; the next query scans again. No duplicate fallback enumeration occurs.
fn build(scope: &mut Scope, display: &Path, needle: &str, output: &Output) -> bool {
    #[cfg(test)]
    ENUMERATIONS.with(|count| count.set(count.get() + 1));
    let Ok(first) = std::fs::read_dir(&scope.root) else {
        output.state.fetch_or(INCOMPLETE, Ordering::Relaxed);
        return false;
    };
    let mut stack = vec![(PathBuf::new(), first)];
    let mut bytes = 0;
    let mut cacheable = true;
    let mut complete = true;
    while !output.cancelled() {
        let Some((parent, directory)) = stack.last_mut() else {
            return cacheable && complete;
        };
        let Some(result) = directory.next() else {
            stack.pop();
            continue;
        };
        let Ok(entry) = result else {
            complete = false;
            output.state.fetch_or(INCOMPLETE, Ordering::Relaxed);
            continue;
        };
        // Windows DirEntry metadata uses enumeration data, with no extra stat.
        use std::os::windows::fs::MetadataExt;
        let Ok(metadata) = entry.metadata() else {
            complete = false;
            output.state.fetch_or(INCOMPLETE, Ordering::Relaxed);
            continue;
        };
        let attr = metadata.file_attributes();
        if !output.settings.accepts(attr) {
            continue;
        }
        let name = entry.file_name();
        let relative = parent.join(&name);
        let lower_name = name.to_string_lossy().to_lowercase();
        let matches = lower_name.contains(needle);
        if cacheable {
            // Include generous per-entry allocation/vector overhead, not only
            // filename payload, so the cap also bounds many very short names.
            bytes += relative.as_os_str().encode_wide().count() * 2 + lower_name.len() + 192;
            if bytes > MAX_BYTES || scope.entries.len() == MAX_ENTRIES {
                scope.entries = Vec::new();
                cacheable = false;
                output.state.fetch_and(!INDEX, Ordering::Relaxed);
                output.state.fetch_or(SCANNER, Ordering::Relaxed);
            } else {
                scope.entries.push(Entry {
                    relative: relative.clone().into_boxed_path(),
                    lower_name: lower_name.into_boxed_str(),
                });
            }
        }
        if matches && !output.send(Hit::from_metadata(display.join(&relative), &metadata)) {
            return false;
        }
        if attr & FILE_ATTRIBUTE_DIRECTORY.0 != 0
            && attr & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
            && output.settings.search_descends(attr)
        {
            match std::fs::read_dir(entry.path()) {
                Ok(directory) => stack.push((relative, directory)),
                Err(_) => {
                    complete = false;
                    output.state.fetch_or(INCOMPLETE, Ordering::Relaxed);
                }
            }
        }
    }
    false
}

#[cfg(test)]
thread_local! { static ENUMERATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::BTreeSet,
        sync::{
            atomic::{AtomicBool, AtomicU64, AtomicU8},
            mpsc::sync_channel,
            Arc,
        },
        time::{Instant, SystemTime, UNIX_EPOCH},
    };

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir().join("opencode").join(format!(
                "rustexplorer-index-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&root).unwrap();
            Self(root)
        }
        fn file(&self, name: &str) {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"index fixture").unwrap();
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn collect(cache: &mut Vec<Scope>, root: &Path, needle: &str) -> (BTreeSet<PathBuf>, u8) {
        let (tx, rx) = sync_channel(20_000);
        let state = Arc::new(AtomicU8::new(0));
        let output = Output::new(
            tx,
            Arc::new(AtomicBool::new(false)),
            state.clone(),
            super::super::test_settings(),
        );
        let canonical = std::fs::canonicalize(root).unwrap();
        assert!(search_cached(
            cache,
            &canonical,
            root.to_path_buf(),
            needle,
            &output
        ));
        drop(output);
        (
            rx.into_iter()
                .map(|hit| hit.path.strip_prefix(root).unwrap().to_path_buf())
                .collect(),
            state.load(Ordering::Relaxed),
        )
    }
    fn wait_dirty(scope: &mut Scope) {
        let start = Instant::now();
        while scope.clean() {
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "notification was lost"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn watcher_rebuilds_after_nested_create_rename_delete_and_attributes() {
        use windows::Win32::Storage::FileSystem::{
            SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
        };
        let fixture = Fixture::new();
        fixture.file("nested/old-match.txt");
        let mut cache = Vec::new();
        let (cold, state) = collect(&mut cache, &fixture.0, "match");
        assert_eq!(cold.len(), 1);
        assert_eq!(state, INDEX);
        fixture.file("nested/new-match.txt");
        wait_dirty(&mut cache[0]);
        assert_eq!(collect(&mut cache, &fixture.0, "match").0.len(), 2);
        std::fs::rename(
            fixture.0.join("nested/old-match.txt"),
            fixture.0.join("nested/renamed.txt"),
        )
        .unwrap();
        wait_dirty(&mut cache[0]);
        assert_eq!(collect(&mut cache, &fixture.0, "renamed").0.len(), 1);
        std::fs::remove_file(fixture.0.join("nested/new-match.txt")).unwrap();
        wait_dirty(&mut cache[0]);
        assert!(collect(&mut cache, &fixture.0, "match").0.is_empty());
        let path = wide_path(&fixture.0.join("nested"));
        unsafe {
            SetFileAttributesW(PCWSTR(path.as_ptr()), FILE_ATTRIBUTE_HIDDEN).unwrap();
        }
        wait_dirty(&mut cache[0]);
        assert!(collect(&mut cache, &fixture.0, "renamed").0.is_empty());
        unsafe {
            SetFileAttributesW(PCWSTR(path.as_ptr()), FILE_ATTRIBUTE_NORMAL).unwrap();
        }
    }

    #[test]
    fn root_replacement_and_removal_invalidate() {
        let fixture = Fixture::new();
        fixture.file("parent/scope/match.txt");
        let root = fixture.0.join("parent/scope");
        let mut cache = Vec::new();
        collect(&mut cache, &root, "match");
        std::fs::rename(&root, fixture.0.join("parent/moved")).unwrap();
        wait_dirty(&mut cache[0]);
        fixture.file("parent/scope/replacement.txt");
        assert!(collect(&mut cache, &root, "match").0.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
        wait_dirty(&mut cache[0]);
    }

    #[test]
    fn active_scope_does_not_block_ancestor_rename() {
        let fixture = Fixture::new();
        fixture.file("parent/scope/match.txt");
        let root = fixture.0.join("parent/scope");
        let mut cache = Vec::new();
        collect(&mut cache, &root, "match");
        std::fs::rename(fixture.0.join("parent"), fixture.0.join("moved")).unwrap();
        wait_dirty(&mut cache[0]);
        fixture.file("parent/scope/new.txt");
        assert!(collect(&mut cache, &root, "match").0.is_empty());
    }

    #[test]
    fn unrelated_changes_preserve_the_warm_index() {
        let fixture = Fixture::new();
        fixture.file("scope/match.txt");
        let root = fixture.0.join("scope");
        let mut cache = Vec::new();
        let cold = collect(&mut cache, &root, "match").0;
        let enumerations = ENUMERATIONS.with(|n| n.get());
        for n in 0..20 {
            fixture.file(&format!("scope-extra/unrelated-{n}.txt"));
        }
        assert_eq!(collect(&mut cache, &root, "match").0, cold);
        assert_eq!(ENUMERATIONS.with(|n| n.get()), enumerations);
    }

    #[test]
    fn notification_filter_handles_unicode_boundaries_and_malformed_records() {
        fn record(name: &str) -> Vec<u8> {
            let name: Vec<_> = name.encode_utf16().collect();
            let mut data = Vec::new();
            data.extend(0u32.to_le_bytes());
            data.extend(1u32.to_le_bytes());
            data.extend((name.len() as u32 * 2).to_le_bytes());
            data.extend(name.into_iter().flat_map(u16::to_le_bytes));
            data
        }
        let scope: Vec<_> = "Users\\Тест\\scope".encode_utf16().collect();
        assert!(changes_affect_scope(
            &record("users\\тест\\SCOPE\\file.txt"),
            &scope
        ));
        assert!(changes_affect_scope(&record("Users\\Тест"), &scope));
        assert!(changes_affect_scope(&record("Users\\Тест\\scope"), &scope));
        assert!(!changes_affect_scope(
            &record("Users\\Тест\\scope-extra\\file.txt"),
            &scope
        ));
        assert!(!changes_affect_scope(
            &record("Users\\Другой\\file.txt"),
            &scope
        ));
        assert!(changes_affect_scope(&record("anything"), &[]));
        assert!(changes_affect_scope(&[], &scope));
        assert!(changes_affect_scope(&record("outside")[..14], &scope));
        let mut chained = record("unrelated");
        chained.resize((chained.len() + 3) & !3, 0);
        let next = chained.len() as u32;
        chained[..4].copy_from_slice(&next.to_le_bytes());
        chained.extend(record("Users\\Тест\\scope\\new.txt"));
        assert!(changes_affect_scope(&chained, &scope));
        chained[..4].copy_from_slice(&1u32.to_le_bytes());
        assert!(changes_affect_scope(&chained, &scope));
    }

    #[test]
    fn scopes_are_isolated_and_warm_query_does_not_enumerate() {
        let fixture = Fixture::new();
        fixture.file("scope/first-match.txt");
        fixture.file("scope-extra/second-match.txt");
        let mut cache = Vec::new();
        let root = fixture.0.join("scope");
        let cold = collect(&mut cache, &root, "match").0;
        let enumerations = ENUMERATIONS.with(|n| n.get());
        assert_eq!(collect(&mut cache, &root, "match").0, cold);
        assert_eq!(ENUMERATIONS.with(|n| n.get()), enumerations);
        assert_eq!(
            cold,
            [PathBuf::from("first-match.txt")].into_iter().collect()
        );
        assert_eq!(
            collect(&mut cache, &fixture.0.join("scope-extra"), "match").0,
            [PathBuf::from("second-match.txt")].into_iter().collect()
        );
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn warm_index_survives_the_query_worker_exiting() {
        let fixture = Fixture::new();
        fixture.file("scope/ТЕСТ-match.txt");
        let root = fixture.0.join("scope");
        let worker_root = root.clone();
        let (cache, cold) = std::thread::spawn(move || {
            let mut cache = Vec::new();
            let cold = collect(&mut cache, &worker_root, "match");
            assert_eq!(ENUMERATIONS.with(|n| n.get()), 1);
            (cache, cold)
        })
        .join()
        .unwrap();
        // The original issuing thread no longer exists. Reuse on new workers
        // must retain both a complete name index and live notifications.
        let worker_root = root.clone();
        let (mut cache, warm) = std::thread::spawn(move || {
            let mut cache = cache;
            let warm = collect(&mut cache, &worker_root, "match");
            assert_eq!(ENUMERATIONS.with(|n| n.get()), 0);
            (cache, warm)
        })
        .join()
        .unwrap();
        assert_eq!(cold, warm);
        fixture.file("scope/created-match.txt");
        wait_dirty(&mut cache[0]);
        assert_eq!(collect(&mut cache, &root, "match").0.len(), 2);
    }

    #[test]
    fn cancellation_during_build_never_publishes_partial_index() {
        let fixture = Fixture::new();
        for n in 0..100 {
            fixture.file(&format!("{n}-match.txt"));
        }
        let (tx, rx) = sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let output = Output::new(
            tx,
            stop.clone(),
            Arc::new(AtomicU8::new(0)),
            super::super::test_settings(),
        );
        let root = fixture.0.clone();
        let worker = std::thread::spawn(move || {
            let mut cache = Vec::new();
            let canonical = std::fs::canonicalize(&root).unwrap();
            assert!(search_cached(
                &mut cache, &canonical, root, "match", &output
            ));
            cache.len()
        });
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        stop.store(true, Ordering::Relaxed);
        worker.thread().unpark();
        assert_eq!(worker.join().unwrap(), 0);
    }

    /// cargo test find::index::tests::benchmark_10k_cold_warm -- --ignored --nocapture
    #[test]
    #[ignore = "creates and cleans 10,000 synthetic files; run explicitly"]
    fn benchmark_10k_cold_warm() {
        use super::super::{Search, RESULT_CAPACITY};

        struct Measurement {
            hits: Vec<Hit>,
            first: Option<Duration>,
            elapsed: Duration,
            enumerations: usize,
        }

        // Exercise the same bounded Hit channel and drain API as the renderer.
        // Keep the cache local so enumeration counts cannot be affected by
        // other tests, and move its live watchers between query workers.
        fn measure(mut cache: Vec<Scope>, root: &Path, needle: &str) -> (Vec<Scope>, Measurement) {
            let (tx, rx) = sync_channel(RESULT_CAPACITY);
            let stop = Arc::new(AtomicBool::new(false));
            let state = Arc::new(AtomicU8::new(0));
            let output = Output::new(
                tx,
                stop.clone(),
                state.clone(),
                super::super::test_settings(),
            );
            let root = root.to_path_buf();
            let needle = needle.to_owned();
            let started = Instant::now();
            let worker = std::thread::spawn(move || {
                let canonical = std::fs::canonicalize(&root).unwrap();
                let before = ENUMERATIONS.with(|n| n.get());
                assert!(search_cached(
                    &mut cache, &canonical, root, &needle, &output
                ));
                let enumerations = ENUMERATIONS.with(|n| n.get()) - before;
                (cache, enumerations)
            });
            let mut search = Search {
                rx,
                stop,
                state,
                worker: worker.thread().clone(),
                done: false,
            };
            let mut first = None;
            let mut hits = Vec::new();
            while search.is_pending() {
                let batch = search.drain(RESULT_CAPACITY);
                if batch.is_empty() {
                    std::thread::yield_now();
                } else {
                    first.get_or_insert_with(|| started.elapsed());
                    hits.extend(batch);
                }
                assert!(started.elapsed() < Duration::from_secs(15));
            }
            let elapsed = started.elapsed();
            assert_eq!(search.state.load(Ordering::Relaxed), INDEX);
            let (cache, enumerations) = worker.join().unwrap();
            (
                cache,
                Measurement {
                    hits,
                    first,
                    elapsed,
                    enumerations,
                },
            )
        }

        let fixture = Fixture::new();
        for n in 0..10_000 {
            fixture.file(&format!("branch-{:02}/item-{n:05}.txt", n % 50));
        }
        let (cache, cold) = measure(Vec::new(), &fixture.0, "item-");
        let (cache, warm) = measure(cache, &fixture.0, "item-");
        let (cache, selective) = measure(cache, &fixture.0, "item-000");
        let (cache, miss) = measure(cache, &fixture.0, "no-such-filename");
        assert_eq!(cold.enumerations, 1);
        assert_eq!(cold.hits.len(), 10_000);
        assert_eq!(warm.hits.len(), 10_000);
        assert_eq!(selective.hits.len(), 100);
        assert!(miss.hits.is_empty());
        let cold_paths: BTreeSet<_> = cold.hits.iter().map(|hit| &hit.path).collect();
        let warm_paths: BTreeSet<_> = warm.hits.iter().map(|hit| &hit.path).collect();
        assert_eq!(cold_paths, warm_paths);
        assert!(warm.hits.iter().all(|hit| {
            !hit.is_dir
                && hit.size == b"index fixture".len() as u64
                && hit.modified > 116_444_736_000_000_000
        }));
        for (label, measurement) in [
            ("cold full delivery", &cold),
            ("warm full delivery", &warm),
            ("warm selective delivery", &selective),
            ("warm no-hit filtering", &miss),
        ] {
            if label != "cold full delivery" {
                assert_eq!(measurement.enumerations, 0, "warm query enumerated");
            }
            eprintln!(
                "10k native search {label}: first={:?}, total={:?}, hits={}, enumerations={}; bounded queue={RESULT_CAPACITY}, no COM",
                measurement.first,
                measurement.elapsed,
                measurement.hits.len(),
                measurement.enumerations
            );
        }
        let scope = &cache[0];
        let payload_bytes: usize = scope
            .entries
            .iter()
            .map(|entry| entry.relative.as_os_str().len() + entry.lower_name.len())
            .sum();
        eprintln!(
            "10k name index: entries={}, entry_struct_bytes={}, immutable path/name payload_bytes={payload_bytes}; in-memory watcher validation, no persisted snapshot",
            scope.entries.len(),
            std::mem::size_of::<Entry>()
        );
    }
}
