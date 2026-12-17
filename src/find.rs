use std::{
    fs::Metadata,
    os::windows::ffi::OsStrExt,
    os::windows::fs::MetadataExt,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc::{sync_channel, Receiver, SyncSender, TryRecvError, TrySendError},
        Arc,
    },
    thread::{self, Thread},
    time::Duration,
};
use windows::{
    core::PCWSTR,
    Win32::Storage::FileSystem::{
        GetFileAttributesExW, GetFileExInfoStandard, GetLogicalDrives, FILE_ATTRIBUTE_DIRECTORY,
        WIN32_FILE_ATTRIBUTE_DATA,
    },
};

#[path = "find/everything.rs"]
mod everything;
#[path = "find/index.rs"]
mod index;
#[path = "find/scanner.rs"]
mod scanner;

pub(crate) use index::FolderWatch;

const SCANNER: u8 = 1;
const EVERYTHING: u8 = 2;
const INCOMPLETE: u8 = 4;
const INDEX: u8 = 8;
const INDEXING: u8 = 16;
const RESULT_CAPACITY: usize = 256;

/// A native search row, fully materialized by the search worker. `modified` is
/// the Windows FILETIME value (100 ns intervals since 1601-01-01 UTC).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub attributes: u32,
    pub size: u64,
    pub modified: u64,
}

impl Hit {
    fn from_metadata(path: PathBuf, metadata: &Metadata) -> Self {
        let attributes = metadata.file_attributes();
        Self {
            name: path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned(),
            path,
            is_dir: attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
            attributes,
            size: metadata.file_size(),
            modified: metadata.last_write_time(),
        }
    }

    // Warm-index and Everything candidates need current on-disk metadata.
    // GetFileAttributesEx returns it in one call, without opening a Shell item
    // or following a reparse-point directory into its target.
    fn read(path: PathBuf) -> Option<Self> {
        let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
        unsafe {
            GetFileAttributesExW(
                PCWSTR(wide_path(&path).as_ptr()),
                GetFileExInfoStandard,
                &mut data as *mut _ as _,
            )
            .ok()?;
        }
        Some(Self {
            name: path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned(),
            path,
            is_dir: data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
            attributes: data.dwFileAttributes,
            size: (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow),
            modified: (u64::from(data.ftLastWriteTime.dwHighDateTime) << 32)
                | u64::from(data.ftLastWriteTime.dwLowDateTime),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchBackend {
    Starting,
    Scanner,
    Everything,
    Index,
    Mixed,
}

pub struct Search {
    rx: Receiver<Hit>,
    stop: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
    worker: Thread,
    done: bool,
}
impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.worker.unpark();
    }
}

struct Output {
    tx: SyncSender<Hit>,
    stop: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
}

impl Output {
    fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn send(&self, mut hit: Hit) -> bool {
        loop {
            if self.cancelled() {
                return false;
            }
            match self.tx.try_send(hit) {
                Ok(()) => return true,
                Err(TrySendError::Disconnected(_)) => return false,
                Err(TrySendError::Full(value)) => {
                    hit = value;
                    // drain and Drop wake us. The timeout also handles a wake
                    // consumed just before the queue became full.
                    thread::park_timeout(Duration::from_millis(20));
                }
            }
        }
    }
}

// Use extended paths for enumeration and attribute checks, but keep ordinary
// paths in the result channel for display and for scope comparisons.
fn wide_path(path: &std::path::Path) -> Vec<u16> {
    let text = path.as_os_str().encode_wide().collect::<Vec<_>>();
    let mut wide = Vec::with_capacity(text.len() + 9);
    if text.starts_with(&[92, 92, 63, 92])
        || !path.is_absolute()
        || path.components().any(|part| {
            matches!(
                part,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        })
    {
        wide.extend_from_slice(&text);
    } else if text.starts_with(&[92, 92]) {
        wide.extend("\\\\?\\UNC\\".encode_utf16());
        wide.extend_from_slice(&text[2..]);
    } else {
        wide.extend("\\\\?\\".encode_utf16());
        wide.extend_from_slice(&text);
    }
    // Extended Win32 paths do not perform slash normalization for us.
    for c in &mut wide {
        if *c == 47 {
            *c = 92;
        }
    }
    wide.push(0);
    wide
}

impl Search {
    pub fn start(scope: &str, query: &str) -> Self {
        let mut dirs = vec![PathBuf::from(scope)];
        if scope.starts_with("::") {
            dirs.clear();
            let drives = unsafe { GetLogicalDrives() };
            for i in 0..26 {
                if drives & (1 << i) != 0 {
                    dirs.push(format!("{}:\\", (b'A' + i) as char).into());
                }
            }
        }
        let (tx, rx) = sync_channel(RESULT_CAPACITY);
        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(AtomicU8::new(0));
        let output = Output {
            tx,
            stop: stop.clone(),
            state: state.clone(),
        };
        let needle = query.trim_matches('*').to_lowercase();
        let worker = thread::spawn(move || {
            for root in dirs {
                if output.cancelled() {
                    break;
                }
                // The built-in scope index needs neither Everything nor a service.
                // Unsupported providers retain the existing direct-search path.
                if !index::search(&root, &needle, &output)
                    && !everything::search(&root, &needle, &output)
                {
                    output.state.fetch_or(SCANNER, Ordering::Relaxed);
                    scanner::search(&root, &needle, &output);
                }
            }
        });
        let worker = worker.thread().clone();
        Self {
            rx,
            stop,
            state,
            worker,
            done: false,
        }
    }

    /// Remains false after completion while Search itself stays in the tab:
    /// Some(Search) is also the application's indication of a search view.
    pub fn is_pending(&self) -> bool {
        !self.done
    }

    pub fn backend(&self) -> SearchBackend {
        match self.state.load(Ordering::Relaxed) & (SCANNER | EVERYTHING | INDEX) {
            SCANNER => SearchBackend::Scanner,
            EVERYTHING => SearchBackend::Everything,
            INDEX => SearchBackend::Index,
            0 => SearchBackend::Starting,
            _ => SearchBackend::Mixed,
        }
    }

    /// The first query (or a query after a directory change) scans the scope.
    /// Later queries reuse its bounded name index while notifications stay clean.
    pub fn is_indexing(&self) -> bool {
        self.state.load(Ordering::Relaxed) & INDEXING != 0
    }

    /// Results can be incomplete after an IPC error, an unreadable directory,
    /// or a scope change during search. Retrying obtains a fresh scope scan.
    pub fn is_incomplete(&self) -> bool {
        self.state.load(Ordering::Relaxed) & INCOMPLETE != 0
    }

    /// Move up to `max` already-materialized rows to the caller. This performs
    /// no filesystem access, COM calls, waiting, or per-row metadata work.
    pub fn drain(&mut self, max: usize) -> Vec<Hit> {
        if self.done || max == 0 {
            return Vec::new();
        }
        let limit = max.min(RESULT_CAPACITY);
        let mut hits = Vec::with_capacity(limit);
        while hits.len() < limit {
            match self.rx.try_recv() {
                Ok(hit) => hits.push(hit),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.done = true;
                    break;
                }
            }
        }
        self.worker.unpark();
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        path::Path,
        sync::atomic::{AtomicU64, AtomicUsize},
        time::{Instant, SystemTime, UNIX_EPOCH},
    };

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir().join("opencode").join(format!(
                "rustexplorer-native-search-{}-{}-{}",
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
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn collect(scope: &Path, query: &str) -> Vec<Hit> {
        let mut search = Search::start(scope.to_str().unwrap(), query);
        let mut hits = Vec::new();
        let start = Instant::now();
        while search.is_pending() {
            let batch = search.drain(7);
            assert!(batch.len() <= 7);
            if batch.is_empty() {
                thread::sleep(Duration::from_millis(1));
            }
            hits.extend(batch);
            assert!(start.elapsed() < Duration::from_secs(5));
        }
        assert!(!search.is_indexing());
        assert!(!search.is_incomplete());
        assert_eq!(search.backend(), SearchBackend::Index);
        assert!(search.drain(7).is_empty());
        hits
    }

    #[test]
    fn native_search_streams_literal_unicode_names_and_filetime_metadata() {
        let fixture = Fixture::new();
        let name = "ТЕСТ [x]+ K 東京 🦀.txt";
        let path = fixture.0.join(name);
        std::fs::write(&path, "Unicode contents 🦀".as_bytes()).unwrap();
        let metadata = std::fs::symlink_metadata(&path).unwrap();
        let expected = Hit::from_metadata(path, &metadata);
        assert!(expected.modified > 116_444_736_000_000_000);
        assert!(!expected.is_dir);
        assert_eq!(expected.name, name);
        assert_eq!(Hit::read(expected.path.clone()), Some(expected.clone()));
        assert_eq!(collect(&fixture.0, "*ТеСт [x]+*"), [expected.clone()]);
        // Unicode lowercase expansion/folding is identical on the warm path.
        assert_eq!(collect(&fixture.0, "k 東京 🦀"), [expected]);

        let directory = fixture.0.join("Каталог 東京");
        std::fs::create_dir(&directory).unwrap();
        let hits = collect(&fixture.0, "КАТАЛОГ");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, directory);
        assert!(hits[0].is_dir);
        assert_ne!(hits[0].attributes & FILE_ATTRIBUTE_DIRECTORY.0, 0);
        assert!(hits[0].modified > 116_444_736_000_000_000);
    }

    #[test]
    fn warm_query_refreshes_size_and_modified_without_rebuilding_names() {
        let fixture = Fixture::new();
        let path = fixture.0.join("current.txt");
        std::fs::write(&path, b"before").unwrap();
        let first = collect(&fixture.0, "current");
        std::fs::write(&path, b"the current longer contents").unwrap();
        let current = std::fs::symlink_metadata(&path).unwrap();
        let second = collect(&fixture.0, "current");
        assert_ne!(first[0].size, second[0].size);
        assert_eq!(second, [Hit::from_metadata(path, &current)]);
    }

    #[test]
    fn draining_keeps_worker_metadata_after_the_path_disappears() {
        let fixture = Fixture::new();
        let path = fixture.0.join("already-materialized.txt");
        std::fs::write(&path, b"materialized in worker").unwrap();
        let (tx, rx) = sync_channel(RESULT_CAPACITY);
        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(AtomicU8::new(INDEX));
        let worker_path = path.clone();
        let worker = thread::spawn(move || {
            let hit = Hit::read(worker_path).unwrap();
            tx.send(hit.clone()).unwrap();
            hit
        });
        let worker_thread = worker.thread().clone();
        let expected = worker.join().unwrap();
        std::fs::remove_file(path).unwrap();
        let mut search = Search {
            rx,
            stop,
            state,
            worker: worker_thread,
            done: false,
        };
        assert_eq!(search.drain(RESULT_CAPACITY), [expected]);
        assert!(!search.is_pending());
    }

    fn synthetic_hit(n: usize) -> Hit {
        Hit {
            path: PathBuf::from(format!("result-{n}.txt")),
            name: format!("result-{n}.txt"),
            is_dir: false,
            attributes: 0x20,
            size: n as u64,
            modified: 123,
        }
    }

    fn bounded_worker() -> (Search, Arc<AtomicUsize>, thread::JoinHandle<usize>) {
        let (tx, rx) = sync_channel(RESULT_CAPACITY);
        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(AtomicU8::new(INDEX));
        let output = Output {
            tx,
            stop: stop.clone(),
            state: state.clone(),
        };
        let produced = Arc::new(AtomicUsize::new(0));
        let worker_produced = produced.clone();
        let worker = thread::spawn(move || {
            for n in 0..RESULT_CAPACITY + 1 {
                if !output.send(synthetic_hit(n)) {
                    return n;
                }
                worker_produced.store(n + 1, Ordering::Release);
            }
            RESULT_CAPACITY + 1
        });
        let search = Search {
            rx,
            stop,
            state,
            worker: worker.thread().clone(),
            done: false,
        };
        (search, produced, worker)
    }

    fn wait_full(produced: &AtomicUsize) {
        let start = Instant::now();
        while produced.load(Ordering::Acquire) < RESULT_CAPACITY {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(produced.load(Ordering::Acquire), RESULT_CAPACITY);
    }

    #[test]
    fn native_queue_applies_backpressure_and_drain_wakes_the_worker() {
        let (mut search, produced, worker) = bounded_worker();
        wait_full(&produced);
        assert!(search.drain(0).is_empty());
        assert_eq!(produced.load(Ordering::Acquire), RESULT_CAPACITY);
        assert_eq!(search.drain(1), [synthetic_hit(0)]);
        let start = Instant::now();
        while !worker.is_finished() {
            assert!(start.elapsed() < Duration::from_secs(1));
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(worker.join().unwrap(), RESULT_CAPACITY + 1);
        assert_eq!(search.drain(usize::MAX).len(), RESULT_CAPACITY);
        assert!(search.drain(1).is_empty());
        assert!(!search.is_pending());
    }

    #[test]
    fn dropping_native_search_cancels_a_full_queue_without_draining() {
        let (search, produced, worker) = bounded_worker();
        wait_full(&produced);
        drop(search);
        let start = Instant::now();
        while !worker.is_finished() {
            assert!(start.elapsed() < Duration::from_secs(1));
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(worker.join().unwrap(), RESULT_CAPACITY);
    }
}
