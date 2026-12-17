//! Background directory enumeration and sorting. No Shell objects enter a row.
use crate::options::{ExtensionCache, Settings};
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender, SyncSender, TryRecvError, TrySendError},
        Arc, LazyLock, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{GetLastError, ERROR_NO_MORE_FILES, HANDLE, HWND, LPARAM, WPARAM},
        Storage::FileSystem::{
            FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
            GetFullPathNameW, FILE_ATTRIBUTE_DIRECTORY, FIND_FIRST_EX_FLAGS,
            FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
        },
        System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
        UI::Shell::{IShellItem2, SHCreateItemFromParsingName},
        UI::WindowsAndMessaging::{PostMessageW, WM_APP},
    },
};

pub const READY: u32 = WM_APP + 48;
const BATCH: usize = 256;
static METADATA_CACHE: LazyLock<Mutex<std::collections::HashMap<String, CachedMetadata>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

#[derive(Clone)]
struct CachedMetadata {
    size: u64,
    modified: u64,
    value: Metadata,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateEventW(security: *const u8, manual: i32, initial: i32, name: *const u16) -> isize;
    fn SetEvent(event: isize) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn WaitForMultipleObjects(
        count: u32,
        handles: *const isize,
        all: i32,
        milliseconds: u32,
    ) -> u32;
}
struct Wake(isize);
impl Wake {
    fn notify(&self) {
        unsafe {
            SetEvent(self.0);
        }
    }
}
impl Drop for Wake {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    /// Original filesystem name; operations must never use the display label.
    pub name: String,
    pub label: String,
    pub is_dir: bool,
    pub attributes: u32,
    pub size: u64,
    pub modified: u64,
    pub created: u64,
    pub metadata: Metadata,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Metadata {
    pub status: String,
    pub type_text: String,
    pub tags: String,
    pub track_number: String,
    pub title: String,
    pub artists: String,
    pub album: String,
    pub length: String,
    pub authors: String,
    pub categories: String,
}

impl Metadata {
    fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Modified,
    Type,
    Size,
}

enum Change {
    Batch(Vec<Entry>),
    Complete(Arc<Vec<Entry>>),
    Metadata(u64, Vec<(PathBuf, Metadata)>),
    Error(String),
}
enum Command {
    Refresh,
    Sort(SortKey, bool),
    Resort(Arc<Vec<Entry>>),
    SearchSort(Arc<Vec<Entry>>, (SortKey, bool)),
}

pub struct Model {
    pub entries: Arc<Vec<Entry>>,
    pub loading: bool,
    pub error: Option<String>,
    pub revision: u64,
    root: PathBuf,
    owner: usize,
    sorted: (SortKey, bool),
    rx: Option<Receiver<Change>>,
    command: Option<Sender<Command>>,
    wake: Option<Arc<Wake>>,
    stop: Arc<AtomicBool>,
    notified: Arc<AtomicBool>,
    metadata_generation: Arc<AtomicU64>,
    search: bool,
    settings: Settings,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            entries: Arc::new(Vec::new()),
            loading: false,
            error: None,
            revision: 0,
            root: PathBuf::new(),
            owner: 0,
            sorted: (SortKey::Name, false),
            rx: None,
            command: None,
            wake: None,
            stop: Arc::new(AtomicBool::new(false)),
            notified: Arc::new(AtomicBool::new(false)),
            metadata_generation: Arc::new(AtomicU64::new(0)),
            search: false,
            settings: Settings::default(),
        }
    }
}
impl Drop for Model {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Model {
    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings;
    }
    fn cancel(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(wake) = self.wake.take() {
            wake.notify();
        }
        self.command.take();
        self.rx.take();
    }
    pub fn navigate(&mut self, root: PathBuf, owner: HWND) {
        self.cancel();
        self.metadata_generation.fetch_add(1, Ordering::AcqRel);
        self.root = root;
        self.owner = owner.0 as usize;
        self.search = false;
        self.entries = Arc::new(Vec::new());
        self.error = None;
        self.loading = true;
        self.revision = self.revision.wrapping_add(1);
        self.start();
    }
    fn start(&mut self) {
        let (tx, rx) = mpsc::sync_channel(2);
        let (command, commands) = mpsc::channel();
        self.stop = Arc::new(AtomicBool::new(false));
        self.notified = Arc::new(AtomicBool::new(false));
        self.rx = Some(rx);
        self.command = Some(command);
        let root = self.root.clone();
        let owner = self.owner;
        let stop = self.stop.clone();
        let notified = self.notified.clone();
        let sorted = self.sorted;
        let settings = self.settings;
        let metadata_generation = self.metadata_generation.clone();
        let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if event == 0 {
            self.loading = false;
            self.error = Some("Не удалось запустить наблюдение за папкой".into());
            return;
        }
        let wake = Arc::new(Wake(event));
        self.wake = Some(wake.clone());
        let spawn = thread::Builder::new()
            .name("filesystem listing".into())
            .spawn(move || {
                worker(
                    root,
                    owner,
                    tx,
                    commands,
                    stop,
                    notified,
                    sorted,
                    wake,
                    settings,
                    metadata_generation,
                );
            });
        if let Err(error) = spawn {
            self.loading = false;
            self.error = Some(error.to_string());
            self.command = None;
        }
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn sort(&self) -> (SortKey, bool) {
        self.sorted
    }
    pub fn refresh(&mut self) {
        if self.search {
            return;
        }
        self.loading = true;
        self.metadata_generation.fetch_add(1, Ordering::AcqRel);
        if !self
            .command
            .as_ref()
            .is_some_and(|tx| tx.send(Command::Refresh).is_ok())
        {
            self.cancel();
            self.start();
        }
        if let Some(wake) = &self.wake {
            wake.notify();
        }
    }
    pub fn set_sort(&mut self, key: SortKey, descending: bool) {
        self.sorted = (key, descending);
        if self.search {
            // A search batch is already a bounded transfer. Sorting the growing
            // result set is deferred until the worker finishes below.
            if !self.loading {
                self.sort_search();
            }
        } else if let Some(tx) = &self.command {
            let _ = tx.send(Command::Sort(key, descending));
        }
        if let Some(wake) = &self.wake {
            wake.notify();
        }
    }
    pub fn begin_search(&mut self, root: PathBuf, owner: HWND) {
        self.cancel();
        self.metadata_generation.fetch_add(1, Ordering::AcqRel);
        self.root = root;
        self.owner = owner.0 as usize;
        self.search = true;
        self.loading = true;
        self.error = None;
        self.entries = Arc::new(Vec::new());
        let (tx, rx) = mpsc::sync_channel(2);
        let (command, commands) = mpsc::channel();
        self.stop = Arc::new(AtomicBool::new(false));
        self.notified = Arc::new(AtomicBool::new(false));
        self.rx = Some(rx);
        self.command = Some(command);
        let stop = self.stop.clone();
        let notified = self.notified.clone();
        let owner = self.owner;
        let spawn = thread::Builder::new()
            .name("search result sorting".into())
            .spawn(move || {
                while let Ok(mut command) = commands.recv() {
                    while let Ok(newer) = commands.try_recv() {
                        command = newer;
                    }
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    if let Command::SearchSort(entries, sorted) = command {
                        let mut entries = (*entries).clone();
                        sort_entries(&mut entries, sorted);
                        if !send(
                            &tx,
                            Change::Complete(Arc::new(entries)),
                            owner,
                            &stop,
                            &notified,
                        ) {
                            break;
                        }
                    }
                }
            });
        if let Err(error) = spawn {
            self.error = Some(error.to_string());
            self.command = None;
        }
        self.revision = self.revision.wrapping_add(1);
    }
    pub fn append_search(&mut self, rows: Vec<Entry>, complete: bool) {
        Arc::make_mut(&mut self.entries).extend(rows);
        self.loading = !complete;
        if complete {
            self.sort_search();
        }
        self.revision = self.revision.wrapping_add(1);
    }
    fn sort_search(&mut self) {
        if let Some(command) = &self.command {
            let _ = command.send(Command::SearchSort(self.entries.clone(), self.sorted));
        }
    }
    pub fn has_updates(&self) -> bool {
        self.notified.load(Ordering::Acquire)
    }
    pub fn receive(&mut self) -> bool {
        let Some(rx) = &self.rx else {
            return false;
        };
        self.notified.store(false, Ordering::Release);
        let mut changed = false;
        // Two bounded messages per paint keep input responsive, even on 100k folders.
        for _ in 0..2 {
            match rx.try_recv() {
                Ok(Change::Batch(batch)) => {
                    Arc::make_mut(&mut self.entries).extend(batch);
                    changed = true;
                }
                Ok(Change::Complete(entries)) => {
                    self.entries = entries;
                    self.loading = false;
                    self.error = None;
                    changed = true;
                }
                Ok(Change::Metadata(generation, values)) => {
                    if generation != self.metadata_generation.load(Ordering::Acquire) {
                        continue;
                    }
                    let mut values: std::collections::HashMap<_, _> = values.into_iter().collect();
                    for entry in Arc::make_mut(&mut self.entries).iter_mut() {
                        if let Some(metadata) = values.remove(&entry.path) {
                            entry.metadata = metadata;
                        }
                    }
                    if self.sorted.0 == SortKey::Type && !self.search {
                        if let Some(command) = &self.command {
                            let _ = command.send(Command::Resort(self.entries.clone()));
                        }
                        if let Some(wake) = &self.wake {
                            wake.notify();
                        }
                    }
                    changed = true;
                }
                Ok(Change::Error(error)) => {
                    self.entries = Arc::new(Vec::new());
                    self.error = Some(error);
                    self.loading = false;
                    changed = true;
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
        changed
    }
}

struct Directory(HANDLE);
impl Drop for Directory {
    fn drop(&mut self) {
        unsafe {
            let _ = FindClose(self.0);
        }
    }
}

pub(super) fn wide_path(path: &Path) -> Vec<u16> {
    let mut text: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .map(|c| if c == 47 { 92 } else { c })
        .chain(Some(0))
        .collect();
    if text.starts_with(&[92, 92, 63, 92]) {
        return text;
    }
    // Normalize '.'/'..' before extended syntax disables Win32 normalization.
    let needed = unsafe { GetFullPathNameW(PCWSTR(text.as_ptr()), None, None) };
    if needed > 0 {
        let mut normalized = vec![0; needed as usize + 1];
        let len = unsafe { GetFullPathNameW(PCWSTR(text.as_ptr()), Some(&mut normalized), None) }
            as usize;
        if len > 0 && len < normalized.len() {
            normalized.truncate(len + 1);
            text = normalized;
        }
    }
    let mut result: Vec<u16> = if text.starts_with(&[92, 92]) {
        r"\\?\UNC\"
            .encode_utf16()
            .chain(text.into_iter().skip(2))
            .collect()
    } else {
        r"\\?\".encode_utf16().chain(text).collect()
    };
    if result.last() != Some(&0) {
        result.push(0);
    }
    result
}

fn enumerate(
    root: &Path,
    stop: &AtomicBool,
    settings: Settings,
    mut publish: impl FnMut(Vec<Entry>) -> bool,
) -> Result<Vec<Entry>, String> {
    let mut data = WIN32_FIND_DATAW::default();
    let pattern = wide_path(&root.join("*"));
    let open = |flags| unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            &mut data as *mut _ as _,
            FindExSearchNameMatch,
            None,
            flags,
        )
    };
    let mut open = open;
    let handle = open(FIND_FIRST_EX_LARGE_FETCH)
        .or_else(|_| open(FIND_FIRST_EX_FLAGS(0)))
        .map_err(|error| error.to_string())?;
    let directory = Directory(handle);
    let mut entries = Vec::new();
    let mut batch = Vec::with_capacity(BATCH);
    let mut preview_sent = false;
    let mut extensions = ExtensionCache::default();
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(Vec::new());
        }
        let end = data
            .cFileName
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(data.cFileName.len());
        let name = OsString::from_wide(&data.cFileName[..end]);
        let text = name.to_string_lossy();
        if text != "." && text != ".." && settings.accepts(data.dwFileAttributes) {
            let is_dir = data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
            let rule = if is_dir {
                Default::default()
            } else {
                extensions.resolve(&text)
            };
            let entry = Entry {
                path: root.join(&name),
                label: settings.display_name(&text, is_dir, rule).to_owned(),
                name: text.into_owned(),
                is_dir,
                attributes: data.dwFileAttributes,
                size: (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow),
                modified: (u64::from(data.ftLastWriteTime.dwHighDateTime) << 32)
                    | u64::from(data.ftLastWriteTime.dwLowDateTime),
                created: (u64::from(data.ftCreationTime.dwHighDateTime) << 32)
                    | u64::from(data.ftCreationTime.dwLowDateTime),
                metadata: Metadata::default(),
            };
            if !preview_sent {
                batch.push(entry.clone());
            }
            entries.push(entry);
            if !preview_sent && batch.len() == BATCH {
                if !publish(std::mem::replace(&mut batch, Vec::with_capacity(BATCH))) {
                    return Ok(Vec::new());
                }
                preview_sent = true;
            }
        }
        if unsafe { FindNextFileW(directory.0, &mut data) }.is_err() {
            if unsafe { GetLastError() } != ERROR_NO_MORE_FILES {
                return Err(windows::core::Error::from_win32().to_string());
            }
            break;
        }
    }
    if !batch.is_empty() && !publish(batch) {
        return Ok(Vec::new());
    }
    Ok(entries)
}

unsafe fn metadata(path: &Path) -> Metadata {
    let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem2>(
        &HSTRING::from(path.to_string_lossy().into_owned()),
        None,
    ) else {
        return Metadata::default();
    };
    let value = |name: PCWSTR| crate::preview::property(&item, name).unwrap_or_default();
    Metadata {
        status: value(w!("System.ItemStatus")),
        type_text: value(w!("System.ItemTypeText")),
        tags: value(w!("System.Keywords")),
        track_number: value(w!("System.Media.TrackNumber")),
        title: value(w!("System.Title")),
        artists: value(w!("System.Music.Artist")),
        album: value(w!("System.Music.AlbumTitle")),
        length: value(w!("System.Media.Duration")),
        authors: value(w!("System.Author")),
        categories: value(w!("System.Category")),
    }
}

fn cached_metadata(entry: &Entry) -> Metadata {
    let key = entry.path.to_string_lossy().to_lowercase();
    if let Ok(cache) = METADATA_CACHE.lock() {
        if let Some(value) = cache
            .get(&key)
            .filter(|value| value.size == entry.size && value.modified == entry.modified)
        {
            return value.value.clone();
        }
    }
    let value = unsafe { metadata(&entry.path) };
    if let Ok(mut cache) = METADATA_CACHE.lock() {
        if cache.len() >= 4096 {
            cache.clear();
        }
        cache.insert(
            key,
            CachedMetadata {
                size: entry.size,
                modified: entry.modified,
                value: value.clone(),
            },
        );
    }
    value
}

fn restore_cached_metadata(entries: &mut [Entry]) {
    let Ok(cache) = METADATA_CACHE.lock() else {
        return;
    };
    for entry in entries {
        if let Some(value) = cache
            .get(&entry.path.to_string_lossy().to_lowercase())
            .filter(|value| value.size == entry.size && value.modified == entry.modified)
        {
            entry.metadata = value.value.clone();
        }
    }
}

fn enrich_metadata(
    entries: &mut Arc<Vec<Entry>>,
    owner: usize,
    tx: &SyncSender<Change>,
    stop: &AtomicBool,
    notified: &AtomicBool,
    generation: u64,
    current_generation: &AtomicU64,
) -> bool {
    let mut batch = Vec::with_capacity(16);
    for entry in Arc::make_mut(entries).iter_mut() {
        if stop.load(Ordering::Relaxed) || current_generation.load(Ordering::Acquire) != generation
        {
            return false;
        }
        if entry.is_dir || !entry.metadata.is_empty() {
            continue;
        }
        let value = cached_metadata(entry);
        if value.is_empty() {
            continue;
        }
        entry.metadata = value.clone();
        batch.push((entry.path.clone(), value));
        if batch.len() == 16 {
            if !send(
                tx,
                Change::Metadata(generation, std::mem::take(&mut batch)),
                owner,
                stop,
                notified,
            ) {
                return false;
            }
        }
    }
    if !batch.is_empty()
        && !send(
            tx,
            Change::Metadata(generation, batch),
            owner,
            stop,
            notified,
        )
    {
        return false;
    }
    true
}

fn start_metadata_worker(
    entries: Arc<Vec<Entry>>,
    owner: usize,
    tx: SyncSender<Change>,
    stop: Arc<AtomicBool>,
    notified: Arc<AtomicBool>,
    generation: u64,
    current_generation: Arc<AtomicU64>,
) {
    let _ = thread::Builder::new()
        .name("filesystem properties".into())
        .spawn(move || {
            let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
            let mut entries = entries;
            let _ = enrich_metadata(
                &mut entries,
                owner,
                &tx,
                &stop,
                &notified,
                generation,
                &current_generation,
            );
            if initialized {
                unsafe { CoUninitialize() };
            }
        });
}

fn sort_entries(entries: &mut [Entry], sorted: (SortKey, bool)) {
    let mut keys: Vec<_> = entries
        .iter()
        .map(|e| {
            (
                e.label.to_lowercase(),
                if !e.metadata.type_text.is_empty() {
                    e.metadata.type_text.to_lowercase()
                } else if e.is_dir {
                    "папка с файлами".to_owned()
                } else {
                    e.path
                        .extension()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase()
                },
            )
        })
        .collect();
    let mut order: Vec<_> = (0..entries.len()).collect();
    order.sort_unstable_by(|a, b| {
        let a = *a;
        let b = *b;
        let field = match sorted.0 {
            SortKey::Name => natural(&keys[a].0, &keys[b].0),
            SortKey::Type => natural(&keys[a].1, &keys[b].1),
            SortKey::Modified => entries[a].modified.cmp(&entries[b].modified),
            SortKey::Size => entries[a].size.cmp(&entries[b].size),
        };
        let field = if sorted.1 { field.reverse() } else { field };
        // Explorer keeps folders first for name order. Other columns control
        // the order; folders precede files only when their property values tie.
        let folders = entries[b].is_dir.cmp(&entries[a].is_dir);
        let primary = if sorted.0 == SortKey::Name {
            folders.then(field)
        } else {
            field.then(folders)
        };
        primary
            .then_with(|| natural(&keys[a].0, &keys[b].0))
            .then_with(|| entries[a].path.cmp(&entries[b].path))
    });
    // Apply the permutation in place; no second set of full path/name strings.
    let mut target = vec![0; order.len()];
    for (to, from) in order.into_iter().enumerate() {
        target[from] = to;
    }
    for index in 0..entries.len() {
        while target[index] != index {
            let other = target[index];
            entries.swap(index, other);
            target.swap(index, other);
        }
    }
    keys.clear();
}

fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let a = a.as_bytes();
    let b = b.as_bytes();
    let (mut x, mut y) = (0, 0);
    while x < a.len() && y < b.len() {
        if a[x].is_ascii_digit() && b[y].is_ascii_digit() {
            let (start_x, start_y) = (x, y);
            while x < a.len() && a[x].is_ascii_digit() {
                x += 1;
            }
            while y < b.len() && b[y].is_ascii_digit() {
                y += 1;
            }
            let mut nx = start_x;
            let mut ny = start_y;
            while nx + 1 < x && a[nx] == b'0' {
                nx += 1;
            }
            while ny + 1 < y && b[ny] == b'0' {
                ny += 1;
            }
            let order = (x - nx)
                .cmp(&(y - ny))
                .then_with(|| a[nx..x].cmp(&b[ny..y]))
                .then_with(|| (x - start_x).cmp(&(y - start_y)));
            if order != Ordering::Equal {
                return order;
            }
        } else {
            let order = a[x].cmp(&b[y]);
            if order != Ordering::Equal {
                return order;
            }
            x += 1;
            y += 1;
        }
    }
    (a.len() - x).cmp(&(b.len() - y))
}

fn send(
    tx: &SyncSender<Change>,
    mut change: Change,
    owner: usize,
    stop: &AtomicBool,
    notified: &AtomicBool,
) -> bool {
    loop {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        match tx.try_send(change) {
            Ok(()) => {
                if !notified.swap(true, Ordering::AcqRel) && owner != 0 {
                    unsafe {
                        let _ = PostMessageW(Some(HWND(owner as _)), READY, WPARAM(0), LPARAM(0));
                    }
                }
                return true;
            }
            Err(TrySendError::Disconnected(_)) => return false,
            Err(TrySendError::Full(value)) => {
                change = value;
                thread::park_timeout(Duration::from_millis(5));
            }
        }
    }
}

fn worker(
    root: PathBuf,
    owner: usize,
    tx: SyncSender<Change>,
    commands: Receiver<Command>,
    stop: Arc<AtomicBool>,
    notified: Arc<AtomicBool>,
    mut sorted: (SortKey, bool),
    wake: Arc<Wake>,
    settings: Settings,
    metadata_generation: Arc<AtomicU64>,
) {
    let mut watch = crate::find::FolderWatch::new(&root);
    let mut entries = Arc::new(Vec::new());
    let mut reload = true;
    let mut first = true;
    let mut fallback = Instant::now();
    let mut retry_missing = false;
    while !stop.load(Ordering::Relaxed) {
        if reload {
            let generation = metadata_generation.fetch_add(1, Ordering::AcqRel) + 1;
            // Arm before enumeration. Keep the previous rows during refresh and
            // replace them atomically only when the fresh traversal is complete.
            if !first {
                watch = crate::find::FolderWatch::new(&root);
            }
            match enumerate(&root, &stop, settings, |mut batch| {
                if !first {
                    return true;
                }
                sort_entries(&mut batch, sorted);
                send(&tx, Change::Batch(batch), owner, &stop, &notified)
            }) {
                Ok(mut found) => {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    sort_entries(&mut found, sorted);
                    restore_cached_metadata(&mut found);
                    entries = Arc::new(found);
                    if !send(
                        &tx,
                        Change::Complete(entries.clone()),
                        owner,
                        &stop,
                        &notified,
                    ) {
                        break;
                    }
                    start_metadata_worker(
                        entries.clone(),
                        owner,
                        tx.clone(),
                        stop.clone(),
                        notified.clone(),
                        generation,
                        metadata_generation.clone(),
                    );
                    retry_missing = false;
                }
                Err(error) => {
                    if !send(&tx, Change::Error(error), owner, &stop, &notified) {
                        break;
                    }
                    retry_missing = true;
                }
            }
            first = false;
            reload = false;
            fallback = Instant::now();
        }
        let mut sort = false;
        let mut handles = vec![wake.0];
        if let Some(event) = watch.as_ref().and_then(|watch| watch.event()) {
            handles.push(event);
        }
        // Fully event-driven when notifications are supported. Unsupported
        // providers get a five-second refresh while the tab remains open.
        unsafe {
            WaitForMultipleObjects(
                handles.len() as u32,
                handles.as_ptr(),
                0,
                if watch.is_some() {
                    u32::MAX
                } else if retry_missing {
                    250
                } else {
                    5000
                },
            );
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
        while let Ok(command) = commands.try_recv() {
            match command {
                Command::Refresh => reload = true,
                Command::Sort(key, descending) => {
                    sorted = (key, descending);
                    sort = true;
                }
                Command::Resort(snapshot) => {
                    entries = snapshot;
                    sort = true;
                }
                Command::SearchSort(_, _) => {}
            }
        }
        if sort && !reload {
            restore_cached_metadata(Arc::make_mut(&mut entries).as_mut_slice());
            sort_entries(Arc::make_mut(&mut entries).as_mut_slice(), sorted);
            if !send(
                &tx,
                Change::Complete(entries.clone()),
                owner,
                &stop,
                &notified,
            ) {
                break;
            }
        }
        if let Some(watch) = &mut watch {
            if !watch.clean() {
                reload = true;
            }
        } else if fallback.elapsed() >= Duration::from_secs(5) {
            reload = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "rustexplorer-model-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        root
    }
    fn wait(model: &mut Model, test: impl Fn(&Model) -> bool) {
        let until = Instant::now() + Duration::from_secs(8);
        loop {
            model.receive();
            if test(model) {
                return;
            }
            assert!(
                Instant::now() < until,
                "model did not reach expected state: {:?}",
                model.error
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    fn real_metadata_sorting_and_live_create_rename_delete() {
        let root = fixture();
        std::fs::write(root.join("Тест.txt"), b"abc").unwrap();
        std::fs::create_dir(root.join("Folder")).unwrap();
        let mut model = Model::default();
        model.navigate(root.clone(), HWND::default());
        wait(&mut model, |m| !m.loading);
        assert!(model.entries[0].is_dir);
        assert_eq!(
            model
                .entries
                .iter()
                .find(|e| e.name == "Тест.txt")
                .unwrap()
                .size,
            3
        );
        std::fs::write(root.join("new.txt"), b"longer").unwrap();
        wait(&mut model, |m| {
            m.entries.iter().any(|e| e.name == "new.txt")
        });
        std::fs::rename(root.join("new.txt"), root.join("renamed.txt")).unwrap();
        wait(&mut model, |m| {
            m.entries.iter().any(|e| e.name == "renamed.txt")
                && !m.entries.iter().any(|e| e.name == "new.txt")
        });
        std::fs::remove_file(root.join("renamed.txt")).unwrap();
        wait(&mut model, |m| m.entries.len() == 2);
        drop(model);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn listing_visibility_and_worker_labels_preserve_original_paths() {
        use crate::options::Key;
        use std::{collections::BTreeSet, os::windows::fs::MetadataExt};
        use windows::Win32::Storage::FileSystem::{
            SetFileAttributesW, FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES,
        };
        let root = fixture();
        for (name, folder, attributes) in [
            ("visible.txt", false, 0),
            ("hidden.txt", false, 2),
            ("system.txt", false, 4),
            ("protected.txt", false, 6),
            (".dotfile", false, 0),
            ("unknown.reopts_unknown_9c2", false, 0),
            ("folder.txt", true, 0),
            ("hidden-folder", true, 2),
        ] {
            let path = root.join(name);
            if folder {
                std::fs::create_dir(&path).unwrap();
            } else {
                std::fs::write(&path, b"owned listing policy fixture").unwrap();
            }
            if attributes != 0 {
                unsafe {
                    SetFileAttributesW(
                        PCWSTR(wide_path(&path).as_ptr()),
                        FILE_FLAGS_AND_ATTRIBUTES(attributes),
                    )
                    .unwrap();
                }
            }
        }
        for bits in 0..8 {
            let mut settings = Settings::default();
            for (bit, key) in [Key::ShowHidden, Key::ShowProtected, Key::HideExtensions]
                .into_iter()
                .enumerate()
            {
                settings.set(key, (bits >> bit) & 1);
            }
            let entries = enumerate(&root, &AtomicBool::new(false), settings, |_| true).unwrap();
            let names: BTreeSet<_> = entries.iter().map(|e| e.name.as_str()).collect();
            let mut expected = BTreeSet::from([
                "visible.txt",
                "system.txt",
                ".dotfile",
                "unknown.reopts_unknown_9c2",
                "folder.txt",
            ]);
            if bits & 1 != 0 {
                expected.extend(["hidden.txt", "hidden-folder"]);
            }
            if bits & 3 == 3 {
                expected.insert("protected.txt");
            }
            assert_eq!(names, expected, "policy={bits}");
            for entry in &entries {
                assert_eq!(entry.path, root.join(&entry.name));
                assert_eq!(
                    entry.attributes,
                    std::fs::metadata(&entry.path).unwrap().file_attributes()
                );
                if entry.name == "visible.txt" {
                    assert_eq!(
                        entry.label,
                        if bits & 4 != 0 {
                            "visible"
                        } else {
                            "visible.txt"
                        }
                    );
                }
                if entry.is_dir || entry.name == ".dotfile" || entry.name.starts_with("unknown.") {
                    assert_eq!(entry.label, entry.name);
                }
            }
        }
        for entry in std::fs::read_dir(&root).unwrap().flatten() {
            unsafe {
                SetFileAttributesW(
                    PCWSTR(wide_path(&entry.path()).as_ptr()),
                    FILE_ATTRIBUTE_NORMAL,
                )
                .unwrap();
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn navigation_cancels_old_batches_and_sort_is_stable_by_path() {
        let root = fixture();
        let second = fixture();
        for i in 0..800 {
            std::fs::write(root.join(format!("old-{i}.txt")), b"").unwrap();
        }
        std::fs::write(second.join("new.txt"), b"new").unwrap();
        let mut model = Model::default();
        model.navigate(root.clone(), HWND::default());
        model.navigate(second.clone(), HWND::default());
        wait(&mut model, |m| !m.loading);
        assert_eq!(model.entries.len(), 1);
        assert_eq!(model.entries[0].name, "new.txt");
        drop(model);
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(second).unwrap();
    }

    #[test]
    fn name_sort_keeps_directories_first_but_other_columns_sort_by_value() {
        let mut rows: Vec<_> = [
            "File10",
            "File02",
            "File2",
            "File9999999999999999999999",
            "File3",
        ]
        .into_iter()
        .map(|name| Entry {
            path: PathBuf::from(name),
            name: name.into(),
            label: name.into(),
            is_dir: false,
            attributes: 0,
            size: 0,
            modified: 0,
            created: 0,
            metadata: Default::default(),
        })
        .collect();
        rows.push(Entry {
            path: PathBuf::from("ZFolder"),
            name: "ZFolder".into(),
            label: "ZFolder".into(),
            is_dir: true,
            attributes: 0x10,
            size: 0,
            modified: 0,
            created: 0,
            metadata: Default::default(),
        });
        sort_entries(&mut rows, (SortKey::Name, false));
        assert_eq!(
            rows.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            [
                "ZFolder",
                "File2",
                "File02",
                "File3",
                "File10",
                "File9999999999999999999999"
            ]
        );
        rows[0].modified = 10;
        rows[1].modified = 10;
        rows[2].modified = 20;
        rows[3].modified = 40;
        rows[4].modified = 50;
        rows[5].modified = 15;
        sort_entries(&mut rows, (SortKey::Modified, false));
        assert_eq!(
            rows.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            [
                "ZFolder",
                "File2",
                "File9999999999999999999999",
                "File02",
                "File3",
                "File10"
            ]
        );
        sort_entries(&mut rows, (SortKey::Name, true));
        assert_eq!(
            rows.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            [
                "ZFolder",
                "File9999999999999999999999",
                "File10",
                "File3",
                "File02",
                "File2"
            ]
        );

        let mut typed = [
            ("z.txt", "Text Document", false),
            ("a.bin", "Archive", false),
            ("folder", "Folder", true),
            ("b.bin", "Archive", false),
        ]
        .into_iter()
        .map(|(name, kind, is_dir)| Entry {
            path: PathBuf::from(name),
            name: name.into(),
            label: name.into(),
            is_dir,
            attributes: if is_dir { 0x10 } else { 0 },
            size: 0,
            modified: 0,
            created: 0,
            metadata: Metadata {
                type_text: kind.into(),
                ..Default::default()
            },
        })
        .collect::<Vec<_>>();
        sort_entries(&mut typed, (SortKey::Type, false));
        assert_eq!(
            typed
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["a.bin", "b.bin", "folder", "z.txt"]
        );
    }

    #[test]
    fn live_writes_root_replacement_and_ancestor_rename_remain_current() {
        let parent = fixture();
        let root = parent.join("Scope");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("current.txt"), b"old").unwrap();
        let mut model = Model::default();
        model.navigate(root.clone(), HWND::default());
        wait(&mut model, |m| !m.loading);
        std::fs::write(root.join("current.txt"), b"fresh contents").unwrap();
        wait(&mut model, |m| {
            m.entries.first().is_some_and(|e| e.size == 14)
        });
        let renamed = parent.with_extension("moved");
        // An open folder tab must not prevent a user's ancestor rename.
        std::fs::rename(&parent, &renamed).unwrap();
        wait(&mut model, |m| m.error.is_some() && m.entries.is_empty());
        std::fs::create_dir(&parent).unwrap();
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("replacement.txt"), b"new").unwrap();
        wait(&mut model, |m| {
            m.entries.len() == 1 && m.entries[0].name == "replacement.txt"
        });
        drop(model);
        std::fs::remove_dir_all(&parent).unwrap();
        std::fs::remove_dir_all(renamed).unwrap();
    }

    #[test]
    fn extended_paths_normalize_before_prefix_and_preserve_utf16() {
        let normalized = wide_path(Path::new(r"C:\test\..\Тест"));
        assert_eq!(
            String::from_utf16_lossy(&normalized[..normalized.len() - 1]),
            r"\\?\C:\Тест"
        );
        let name = OsString::from_wide(&[b'C' as u16, 58, 92, 0xd800]);
        let normalized = wide_path(Path::new(&name));
        assert_eq!(normalized[normalized.len() - 2], 0xd800);
    }
}
