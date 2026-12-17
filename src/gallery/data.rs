use super::*;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    os::windows::fs::MetadataExt,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Storage::FileSystem::*,
    System::{
        Com::{
            StructuredStorage::{PropVariantToFileTime, PropVariantToUInt32},
            *,
        },
        Time::FileTimeToSystemTime,
        Variant::PSTF_UTC,
    },
    UI::Shell::PropertiesSystem::{
        IPropertyStore, PSGetPropertyKeyFromName, GPS_FASTPROPERTIESONLY,
    },
};

pub const READY: u32 = WM_APP + 47;
const IMAGE_BYTES: usize = 24 * 1024 * 1024;
const SCALED_BYTES: usize = 12 * 1024 * 1024;

#[derive(Clone, PartialEq)]
pub struct Entry {
    pub path: String,
    pub name: String,
    pub date: u64,
    pub year: u16,
    pub month: u16,
    pub aspect: f32,
    pub stamp: (u64, u64),
}

unsafe fn key(name: PCWSTR) -> Option<PROPERTYKEY> {
    let mut key = PROPERTYKEY::default();
    PSGetPropertyKeyFromName(name, &mut key).ok()?;
    Some(key)
}

struct Snapshot {
    entries: Vec<Entry>,
    complete: bool,
}

unsafe fn enumerate(
    previous: Vec<Entry>,
    settings: options::Settings,
    stop: &AtomicBool,
    publish: impl Fn(Snapshot) -> bool,
) -> Result<()> {
    let started = Instant::now();
    diagnostics::trace("Gallery collection: begin");
    let previous: HashMap<_, _> = previous
        .into_iter()
        .map(|e| (e.path.to_lowercase(), e))
        .collect();
    let root: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(PATH), None)?;
    let items: IEnumShellItems = root.BindToHandler(None, &BHID_EnumItems)?;
    let date_key = key(w!("System.ItemDate"));
    let width_key = key(w!("System.Image.HorizontalSize"));
    let height_key = key(w!("System.Image.VerticalSize"));
    let mut entries = Vec::new();
    let mut enrich = Vec::new();
    let mut known = HashSet::new();
    let mut extensions = options::ExtensionCache::default();
    loop {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let mut slot = [None];
        items.Next(&mut slot, None)?;
        let Some(item) = slot[0].take() else { break };
        let Some(path) = location::name(&item, SIGDN_FILESYSPATH) else {
            continue;
        };
        if !known.insert(path.to_lowercase()) {
            continue;
        }
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        if !metadata.is_file() || !settings.accepts(metadata.file_attributes()) {
            continue;
        }
        let real_name = std::path::Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default();
        let label = settings
            .display_name(&real_name, false, extensions.resolve(&real_name))
            .to_owned();
        let stamp = (metadata.last_write_time(), metadata.len());
        if let Some(old) = previous
            .get(&path.to_lowercase())
            .filter(|e| e.stamp == stamp)
        {
            let mut old = old.clone();
            old.name = label;
            entries.push(old);
            continue;
        }
        let properties = item.cast::<IShellItem2>().ok();
        // Opening only the fast store avoids synchronously loading an image
        // property handler for every file before the first thumbnail is shown.
        let store = properties.as_ref().and_then(|p| {
            p.GetPropertyStore::<IPropertyStore>(GPS_FASTPROPERTIESONLY)
                .ok()
        });
        let date = store
            .as_ref()
            .zip(date_key.as_ref())
            .and_then(|(i, k)| i.GetValue(k).ok())
            .and_then(|v| PropVariantToFileTime(&v, PSTF_UTC).ok())
            .map(|t| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64)
            .filter(|t| *t != 0);
        let dimension = |key: Option<&PROPERTYKEY>| {
            store
                .as_ref()
                .zip(key)
                .and_then(|(i, k)| i.GetValue(k).ok())
                .and_then(|v| PropVariantToUInt32(&v).ok())
                .filter(|v| *v > 0)
        };
        let dimensions = dimension(width_key.as_ref()).zip(dimension(height_key.as_ref()));
        if !settings.enabled(options::Key::IconsOnly)
            && (date.is_none() || dimensions.is_none())
            && metadata.file_attributes() & (FILE_ATTRIBUTE_OFFLINE.0 | 0x00400000 | 0x00040000)
                == 0
        {
            enrich.push((path.clone(), date.is_none(), dimensions.is_none()));
        }
        let aspect = dimensions.map_or(1.5, |(w, h)| (w as f32 / h as f32).clamp(0.35, 3.5));
        let date = date.unwrap_or(metadata.last_write_time());
        let mut time = SYSTEMTIME::default();
        let _ = FileTimeToSystemTime(
            &FILETIME {
                dwLowDateTime: date as u32,
                dwHighDateTime: (date >> 32) as u32,
            },
            &mut time,
        );
        entries.push(Entry {
            name: label,
            path,
            date,
            year: time.wYear,
            month: time.wMonth,
            aspect,
            stamp,
        });
    }
    entries.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.path.cmp(&b.path)));
    diagnostics::trace(format!(
        "Gallery collection: {} entries in {:?}",
        entries.len(),
        started.elapsed()
    ));
    if enrich.is_empty() {
        publish(Snapshot {
            entries,
            complete: true,
        });
        return Ok(());
    }
    if !publish(Snapshot {
        entries: entries.clone(),
        complete: false,
    }) {
        return Ok(());
    }
    // Fill missing capture dates and dimensions after the complete, current
    // file list is visible. This work stays off the window and decoder threads.
    let indices: HashMap<_, _> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.path.clone(), i))
        .collect();
    for (path, missing_date, missing_dimensions) in enrich {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let Ok(item) =
            SHCreateItemFromParsingName::<_, _, IShellItem2>(&HSTRING::from(&path), None)
        else {
            continue;
        };
        let entry = &mut entries[indices[&path]];
        if missing_date {
            if let Some(date) = date_key.as_ref().and_then(|k| item.GetFileTime(k).ok()) {
                let date_value = ((date.dwHighDateTime as u64) << 32) | date.dwLowDateTime as u64;
                if date_value != 0 {
                    let mut time = SYSTEMTIME::default();
                    if FileTimeToSystemTime(&date, &mut time).is_ok() {
                        entry.date = date_value;
                        entry.year = time.wYear;
                        entry.month = time.wMonth;
                    }
                }
            }
        }
        if missing_dimensions && !stop.load(Ordering::Acquire) {
            if let Some((w, h)) = width_key
                .as_ref()
                .and_then(|k| item.GetUInt32(k).ok())
                .zip(height_key.as_ref().and_then(|k| item.GetUInt32(k).ok()))
                .filter(|(w, h)| *w > 0 && *h > 0)
            {
                entry.aspect = (w as f32 / h as f32).clamp(0.35, 3.5);
            }
        }
    }
    entries.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.path.cmp(&b.path)));
    diagnostics::trace(format!(
        "Gallery metadata: complete in {:?}",
        started.elapsed()
    ));
    publish(Snapshot {
        entries,
        complete: true,
    });
    Ok(())
}

#[derive(Clone)]
struct Request {
    path: String,
    stamp: (u64, u64),
    edge: i32,
    icons_only: bool,
    generation: usize,
}
struct Completed {
    request: Request,
    image: Option<preview::Bitmap>,
}
#[derive(Default)]
struct Queue {
    jobs: VecDeque<Request>,
    active: HashSet<String>,
    scrolling: bool,
    stop: bool,
}
#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
    owner: AtomicUsize,
    generation: AtomicUsize,
}

struct Cached {
    image: Option<preview::Bitmap>,
    stamp: (u64, u64),
    bytes: usize,
    edge: i32,
    used: u64,
    scaled: Option<(i32, i32, preview::Bitmap)>,
    arrived: Instant,
}

pub struct Library {
    pub entries: Vec<Entry>,
    pub loaded: bool,
    pub error: bool,
    pub revision: u64,
    loader: Option<mpsc::Receiver<Result<Snapshot>>>,
    collection_stop: Arc<AtomicBool>,
    reload_metadata: bool,
    reload: bool,
    checked: Instant,
    shared: Arc<Shared>,
    images: mpsc::Receiver<Completed>,
    sender: Option<mpsc::SyncSender<Completed>>,
    cache: HashMap<String, Cached>,
    clock: u64,
    owner: usize,
    plan: Vec<usize>,
    icons_only: bool,
    generation: usize,
}

impl Default for Library {
    fn default() -> Self {
        let shared = Arc::new(Shared::default());
        let (tx, images) = mpsc::sync_channel(8);
        Self {
            entries: vec![],
            loaded: false,
            error: false,
            revision: 0,
            loader: None,
            collection_stop: Arc::new(AtomicBool::new(false)),
            reload_metadata: false,
            reload: false,
            checked: Instant::now() - Duration::from_secs(60),
            shared,
            images,
            sender: Some(tx),
            cache: HashMap::new(),
            clock: 0,
            owner: 0,
            plan: vec![],
            icons_only: false,
            generation: 0,
        }
    }
}

impl Library {
    fn cancel_collection(&mut self) {
        self.collection_stop.store(true, Ordering::Release);
        self.loader = None;
        self.reload = false;
    }
    fn set_icons_only(&mut self, icons_only: bool) {
        if self.icons_only == icons_only {
            return;
        }
        self.icons_only = icons_only;
        self.cancel_collection();
        self.loaded = false;
        // Icons-only collections skip slow dimensions/date enrichment. Rebuild
        // metadata on a policy switch rather than reusing that partial snapshot.
        self.reload_metadata = true;
        self.generation = self.generation.wrapping_add(1);
        let mut queue = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        self.shared
            .generation
            .store(self.generation, Ordering::Release);
        queue.jobs.clear();
        queue.active.clear();
        self.cache.clear();
        self.plan.clear();
    }
    fn start_workers(&mut self) {
        let Some(tx) = self.sender.take() else { return };
        // Two STAs bound simultaneous decodes. No Shell interface crosses threads.
        for number in 0..2 {
            let shared = self.shared.clone();
            let tx = tx.clone();
            let _ = std::thread::Builder::new()
                .name(format!("gallery-image-{number}"))
                .spawn(move || unsafe {
                    if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                        return;
                    }
                    loop {
                        let request = {
                            let mut queue = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
                            // During continuous scrolling, decoding files that
                            // leave the viewport immediately wastes a CPU core.
                            // Cached tiles still draw at the normal frame rate;
                            // both decoders resume when the viewport settles.
                            while !queue.stop
                                && (queue.jobs.is_empty()
                                    || (queue.scrolling && !queue.active.is_empty()))
                            {
                                queue = shared.wake.wait(queue).unwrap_or_else(|e| e.into_inner());
                            }
                            if queue.stop {
                                break;
                            }
                            let request = queue.jobs.pop_front().unwrap();
                            queue.active.insert(request.path.clone());
                            request
                        };
                        if request.generation != shared.generation.load(Ordering::Acquire) {
                            continue;
                        }
                        let image = thumbnail(&request.path, request.edge, request.icons_only);
                        let current = {
                            let q = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
                            !q.stop
                                && request.generation == shared.generation.load(Ordering::Acquire)
                        };
                        if current {
                            if tx.send(Completed { request, image }).is_err() {
                                break;
                            }
                            let owner = shared.owner.load(Ordering::Relaxed);
                            if owner != 0 {
                                PostMessageW(Some(HWND(owner as _)), READY, WPARAM(0), LPARAM(0));
                            }
                        }
                    }
                    CoUninitialize();
                });
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        self.collection_stop.store(true, Ordering::Release);
        let mut queue = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.stop = true;
        queue.jobs.clear();
        self.shared.wake.notify_all();
    }
}

#[cfg(test)]
mod options_tests {
    use super::*;
    #[test]
    fn icons_only_retires_pending_cache_and_late_results_without_losing_collection() {
        let mut library = Library::default();
        library.entries.push(Entry {
            path: "owned.png".into(),
            name: "owned.png".into(),
            date: 0,
            year: 2026,
            month: 12,
            aspect: 1.5,
            stamp: (17, 42),
        });
        let tx = library.sender.take().unwrap();
        let (collection_tx, collection_rx) = mpsc::sync_channel(2);
        library.loader = Some(collection_rx);
        let old_collection = library.collection_stop.clone();
        let old = Request {
            path: "owned.png".into(),
            stamp: (17, 42),
            edge: 96,
            icons_only: false,
            generation: 0,
        };
        library
            .shared
            .queue
            .lock()
            .unwrap()
            .jobs
            .push_back(old.clone());
        library.cache.insert(
            "owned.png".into(),
            Cached {
                image: None,
                stamp: (17, 42),
                bytes: 0,
                edge: 96,
                used: 0,
                scaled: None,
                arrived: Instant::now(),
            },
        );
        library.set_icons_only(true);
        assert!(old_collection.load(Ordering::Acquire));
        assert!(collection_tx
            .try_send(Ok(Snapshot {
                entries: vec![],
                complete: true
            }))
            .is_err());
        assert!(library.reload_metadata);
        assert_eq!(library.entries.len(), 1);
        assert!(library.cache.is_empty());
        assert!(library.shared.queue.lock().unwrap().jobs.is_empty());
        library.prioritize(&[(0, 96)], false);
        let icons = library
            .shared
            .queue
            .lock()
            .unwrap()
            .jobs
            .front()
            .unwrap()
            .clone();
        assert!(icons.icons_only);
        assert_eq!(icons.generation, 1);
        library
            .shared
            .queue
            .lock()
            .unwrap()
            .active
            .insert("owned.png".into());
        assert!(tx
            .send(Completed {
                request: old.clone(),
                image: None
            })
            .is_ok());
        assert!(!library.receive());
        assert!(library.cache.is_empty());
        assert!(library
            .shared
            .queue
            .lock()
            .unwrap()
            .active
            .contains("owned.png"));
        library.set_icons_only(false);
        assert!(tx
            .send(Completed {
                request: icons,
                image: None
            })
            .is_ok());
        assert!(tx
            .send(Completed {
                request: old,
                image: None
            })
            .is_ok());
        assert!(!library.receive());
        assert!(library.cache.is_empty());
        library.prioritize(&[(0, 96)], false);
        let queue = library.shared.queue.lock().unwrap();
        assert!(!queue.jobs.front().unwrap().icons_only);
        assert_eq!(queue.jobs.front().unwrap().generation, 2);
    }
}

unsafe fn thumbnail(path: &str, edge: i32, icons_only: bool) -> Option<preview::Bitmap> {
    diagnostics::trace(format!(
        "Gallery media extract: icons_only={icons_only} path={path}"
    ));
    let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
    let factory: IShellItemImageFactory = item.cast().ok()?;
    let size = SIZE { cx: edge, cy: edge };
    if icons_only {
        return factory
            .GetImage(size, SIIGBF_ICONONLY)
            .ok()
            .map(preview::Bitmap);
    }
    let cached = factory
        .GetImage(size, SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY)
        .ok();
    if let Some(bitmap) = cached {
        return Some(preview::Bitmap(bitmap));
    }
    let attrs = GetFileAttributesW(&HSTRING::from(path));
    // An uncached cloud placeholder must not be hydrated by scrolling.
    if attrs == u32::MAX || attrs & (FILE_ATTRIBUTE_OFFLINE.0 | 0x00400000 | 0x00040000) != 0 {
        return None;
    }
    factory
        .GetImage(size, SIIGBF_THUMBNAILONLY | SIIGBF_RESIZETOFIT)
        .ok()
        .map(preview::Bitmap)
}

fn bitmap_bytes(image: &preview::Bitmap) -> usize {
    unsafe {
        let mut bitmap = BITMAP::default();
        GetObjectW(
            image.0.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut bitmap as *mut BITMAP).cast()),
        );
        bitmap.bmWidth.unsigned_abs() as usize * bitmap.bmHeight.unsigned_abs() as usize * 4
    }
}

impl Library {
    pub fn invalidate_options(&mut self, h: HWND) {
        self.set_icons_only(preferences::snapshot().enabled(options::Key::IconsOnly));
        self.cancel_collection();
        self.plan.clear();
        // Keep the previous snapshot so every page can remap its selected paths
        // and visible anchor when the fresh collection is published.
        self.loaded = false;
        self.request(h, true);
    }
    pub fn request(&mut self, h: HWND, force: bool) {
        self.set_icons_only(preferences::snapshot().enabled(options::Key::IconsOnly));
        self.start_workers();
        self.owner = h.0 as usize;
        self.shared.owner.store(self.owner, Ordering::Relaxed);
        if self.loader.is_some() {
            self.reload |= force;
            return;
        }
        if !force && self.loaded && self.checked.elapsed() < Duration::from_secs(15) {
            return;
        }
        self.checked = Instant::now();
        let (tx, rx) = mpsc::sync_channel(2);
        self.loader = Some(rx);
        let owner = self.owner;
        let previous = if std::mem::take(&mut self.reload_metadata) {
            vec![]
        } else {
            self.entries.clone()
        };
        self.collection_stop = Arc::new(AtomicBool::new(false));
        let stop = self.collection_stop.clone();
        let settings = preferences::snapshot();
        let _ = std::thread::Builder::new()
            .name("gallery-collection".into())
            .spawn(move || unsafe {
                let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
                let result = if initialized {
                    enumerate(previous, settings, &stop, |snapshot| {
                        if stop.load(Ordering::Acquire) {
                            return false;
                        }
                        if tx.send(Ok(snapshot)).is_err() {
                            return false;
                        }
                        PostMessageW(Some(HWND(owner as _)), READY, WPARAM(0), LPARAM(0));
                        true
                    })
                } else {
                    Err(E_FAIL.into())
                };
                if initialized {
                    CoUninitialize();
                }
                if let Err(error) = result {
                    let _ = tx.send(Err(error));
                    PostMessageW(Some(HWND(owner as _)), READY, WPARAM(0), LPARAM(0));
                }
            });
    }

    pub fn receive(&mut self) -> bool {
        let mut changed = false;
        if let Some(result) = self.loader.as_ref().and_then(|rx| rx.try_recv().ok()) {
            let complete = result.as_ref().map_or(true, |s| s.complete);
            if complete {
                self.loader = None;
                self.checked = Instant::now();
            }
            changed |= !self.loaded || self.error;
            self.loaded = true;
            match result {
                Ok(Snapshot { entries, .. }) => {
                    self.error = false;
                    if self.entries != entries {
                        self.entries = entries;
                        self.revision += 1;
                        changed = true;
                        let stamps: HashMap<_, _> = self
                            .entries
                            .iter()
                            .map(|e| (e.path.as_str(), e.stamp))
                            .collect();
                        self.cache
                            .retain(|path, c| stamps.get(path.as_str()) == Some(&c.stamp));
                        self.plan.clear();
                    }
                }
                Err(_) => {
                    diagnostics::trace("Gallery collection: failed");
                    self.error = true;
                    changed = true;
                }
            }
            if complete && std::mem::take(&mut self.reload) {
                self.request(HWND(self.owner as _), true);
            }
        }
        for _ in 0..8 {
            let Ok(done) = self.images.try_recv() else {
                break;
            };
            if done.request.generation != self.generation {
                continue;
            }
            self.shared
                .queue
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .active
                .remove(&done.request.path);
            self.shared.wake.notify_one();
            if !self
                .entries
                .iter()
                .any(|e| e.path == done.request.path && e.stamp == done.request.stamp)
            {
                continue;
            }
            let bytes = done.image.as_ref().map_or(0, bitmap_bytes);
            // Replacing a small thumbnail with a sharper one must not fade an
            // already visible picture back in from its placeholder.
            let arrived = self
                .cache
                .get(&done.request.path)
                .filter(|c| c.image.is_some())
                .map_or_else(Instant::now, |c| c.arrived);
            let used = self
                .plan
                .iter()
                .position(|i| {
                    self.entries
                        .get(*i)
                        .is_some_and(|e| e.path == done.request.path)
                })
                .map_or(self.clock.saturating_sub(2048), |position| {
                    self.clock.saturating_sub(position.min(1023) as u64)
                });
            self.cache.insert(
                done.request.path,
                Cached {
                    image: done.image,
                    bytes,
                    edge: done.request.edge,
                    stamp: done.request.stamp,
                    used,
                    scaled: None,
                    arrived,
                },
            );
            changed = true;
        }
        self.trim();
        changed
    }

    pub fn prioritize(&mut self, requests: &[(usize, i32)], scrolling: bool) {
        self.clock = self.clock.saturating_add(2048);
        self.plan = requests.iter().map(|(index, _)| *index).collect();
        let mut queue = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.scrolling = scrolling;
        queue.jobs.clear();
        for (priority, (index, edge)) in requests.iter().enumerate() {
            let Some(entry) = self.entries.get(*index) else {
                continue;
            };
            if let Some(cached) = self.cache.get_mut(&entry.path) {
                // Visible requests precede prefetch. Keep useful higher quality
                // images, but shrink them after a large zoom-out so the visible
                // set continues to fit inside the same memory budget.
                cached.used = self.clock.saturating_sub(priority.min(1023) as u64);
                if (cached.image.is_some() && cached.edge >= *edge && cached.edge < edge * 2)
                    || (cached.image.is_none()
                        && cached.arrived.elapsed() < Duration::from_secs(30))
                {
                    continue;
                }
            }
            if queue.active.contains(&entry.path) {
                continue;
            }
            queue.jobs.push_back(Request {
                path: entry.path.clone(),
                stamp: entry.stamp,
                edge: *edge,
                icons_only: self.icons_only,
                generation: self.generation,
            });
            if queue.jobs.len() >= 80 {
                break;
            }
        }
        self.shared.wake.notify_all();
    }

    pub fn trim(&mut self) {
        let mut bytes: usize = self.cache.values().map(|c| c.bytes).sum();
        while bytes > IMAGE_BYTES || self.cache.len() > 256 {
            let Some(path) = self
                .cache
                .iter()
                .min_by_key(|(_, c)| c.used)
                .map(|(p, _)| p.clone())
            else {
                break;
            };
            bytes -= self.cache.remove(&path).unwrap().bytes;
        }
        let mut scaled: usize = self
            .cache
            .values()
            .filter_map(|c| c.scaled.as_ref())
            .map(|(_, _, image)| bitmap_bytes(image))
            .sum();
        if scaled > SCALED_BYTES {
            let mut keys: Vec<_> = self
                .cache
                .iter()
                .map(|(p, c)| (p.clone(), c.used))
                .collect();
            keys.sort_by_key(|(_, u)| *u);
            for (key, _) in keys {
                if scaled <= SCALED_BYTES {
                    break;
                }
                if let Some((_, _, image)) = self.cache.get_mut(&key).unwrap().scaled.take() {
                    scaled -= bitmap_bytes(&image);
                }
            }
        }
    }

    pub fn appearing(&self) -> bool {
        self.plan
            .iter()
            .filter_map(|i| self.entries.get(*i))
            .filter_map(|e| self.cache.get(&e.path))
            .any(|c| c.image.is_some() && c.arrived.elapsed().as_millis() < 130)
    }

    pub unsafe fn draw(
        &mut self,
        dc: HDC,
        source: HDC,
        index: usize,
        rect: RECT,
        reflow: bool,
        animate: bool,
    ) -> bool {
        let Some(entry) = self.entries.get(index) else {
            return false;
        };
        let Some(cached) = self.cache.get_mut(&entry.path) else {
            return false;
        };
        cached.used = self.clock;
        let Some(image) = &cached.image else {
            return false;
        };
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        if w < 1 || h < 1 {
            return false;
        }
        if self.icons_only {
            let mut object = BITMAP::default();
            if GetObjectW(
                image.0.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some((&mut object as *mut BITMAP).cast()),
            ) == 0
            {
                return false;
            }
            let iw = object.bmWidth.max(1);
            let ih = object.bmHeight.abs().max(1);
            let ratio = (w as f32 / iw as f32).min(h as f32 / ih as f32).min(1.);
            let dw = (iw as f32 * ratio).round() as i32;
            let dh = (ih as f32 * ratio).round() as i32;
            let old = SelectObject(source, image.0.into());
            let result = GdiAlphaBlend(
                dc,
                rect.left + (w - dw) / 2,
                rect.top + (h - dh) / 2,
                dw,
                dh,
                source,
                0,
                0,
                iw,
                ih,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                },
            )
            .as_bool();
            SelectObject(source, old);
            return result;
        }
        if cached.scaled.is_none()
            || (!reflow
                && !cached
                    .scaled
                    .as_ref()
                    .is_some_and(|(cw, ch, _)| *cw == w && *ch == h))
        {
            let target = CreateCompatibleDC(Some(dc));
            let bitmap = CreateCompatibleBitmap(dc, w, h);
            if bitmap.is_invalid() || target.is_invalid() {
                DeleteObject(bitmap.into());
                DeleteDC(target);
                return false;
            }
            let old = SelectObject(target, bitmap.into());
            let prev = SelectObject(source, image.0.into());
            let mut object = BITMAP::default();
            GetObjectW(
                image.0.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some((&mut object as *mut BITMAP).cast()),
            );
            let ratio = (w as f32 / object.bmWidth.max(1) as f32)
                .max(h as f32 / object.bmHeight.max(1) as f32);
            let sw = (w as f32 / ratio).round() as i32;
            let sh = (h as f32 / ratio).round() as i32;
            SetStretchBltMode(target, HALFTONE);
            SetBrushOrgEx(target, 0, 0, None);
            StretchBlt(
                target,
                0,
                0,
                w,
                h,
                Some(source),
                (object.bmWidth - sw) / 2,
                (object.bmHeight - sh) / 2,
                sw,
                sh,
                SRCCOPY,
            );
            SelectObject(source, prev);
            SelectObject(target, old);
            DeleteDC(target);
            cached.scaled = Some((w, h, preview::Bitmap(bitmap)));
        }
        let (sw, sh, bitmap) = cached.scaled.as_ref().unwrap();
        let old = SelectObject(source, bitmap.0.into());
        let alpha = if animate {
            (cached.arrived.elapsed().as_secs_f32() / 0.13).min(1.)
        } else {
            1.
        };
        if alpha < 1. {
            GdiAlphaBlend(
                dc,
                rect.left,
                rect.top,
                w,
                h,
                source,
                0,
                0,
                *sw,
                *sh,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: (alpha * 255.) as u8,
                    AlphaFormat: 0,
                },
            );
        } else if w == *sw && h == *sh {
            BitBlt(dc, rect.left, rect.top, w, h, Some(source), 0, 0, SRCCOPY);
        } else {
            SetStretchBltMode(dc, COLORONCOLOR);
            StretchBlt(
                dc,
                rect.left,
                rect.top,
                w,
                h,
                Some(source),
                0,
                0,
                *sw,
                *sh,
                SRCCOPY,
            );
        }
        SelectObject(source, old);
        true
    }
}
