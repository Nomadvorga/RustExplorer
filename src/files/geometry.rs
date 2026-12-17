//! Filename measurement belongs to a sleeping worker, never the paint DC.
//! Sparse immutable indexes let the UI adopt a batch in O(1), query rows in
//! O(log n), and keep its previous snapshot throughout a pointer gesture.
use super::super::model::Entry;
use std::{
    ops::Range,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Condvar, Mutex, Weak,
    },
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::PostMessageW};

const CACHE_KEYS: usize = 3;
const CACHE_BYTES: usize = 48 * 1024 * 1024;
const SLICE: Duration = Duration::from_millis(8);
const PUBLISH: Duration = Duration::from_millis(32);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Font {
    height: i32,
    width: i32,
    escapement: i32,
    orientation: i32,
    weight: i32,
    attributes: [u8; 8],
    face: [u16; 32],
}
impl Font {
    pub unsafe fn from_handle(font: HFONT) -> Self {
        let mut value = LOGFONTW::default();
        GetObjectW(
            font.into(),
            std::mem::size_of::<LOGFONTW>() as i32,
            Some((&mut value as *mut LOGFONTW).cast()),
        );
        Self {
            height: value.lfHeight,
            width: value.lfWidth,
            escapement: value.lfEscapement,
            orientation: value.lfOrientation,
            weight: value.lfWeight,
            attributes: [
                value.lfItalic,
                value.lfUnderline,
                value.lfStrikeOut,
                value.lfCharSet.0,
                value.lfOutPrecision.0,
                value.lfClipPrecision.0,
                value.lfQuality.0,
                value.lfPitchAndFamily,
            ],
            face: value.lfFaceName,
        }
    }
    fn logical(&self) -> LOGFONTW {
        LOGFONTW {
            lfHeight: self.height,
            lfWidth: self.width,
            lfEscapement: self.escapement,
            lfOrientation: self.orientation,
            lfWeight: self.weight,
            lfItalic: self.attributes[0],
            lfUnderline: self.attributes[1],
            lfStrikeOut: self.attributes[2],
            lfCharSet: FONT_CHARSET(self.attributes[3]),
            lfOutPrecision: FONT_OUTPUT_PRECISION(self.attributes[4]),
            lfClipPrecision: FONT_CLIP_PRECISION(self.attributes[5]),
            lfQuality: FONT_QUALITY(self.attributes[6]),
            lfPitchAndFamily: self.attributes[7],
            lfFaceName: self.face,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Format {
    pub font: Font,
    pub dpi: i32,
    pub scale: u32,
    /// Physical label width; zero means a single-line List measurement.
    pub width: i32,
}

#[derive(Default, Clone)]
struct Node {
    left: Option<Arc<Node>>,
    right: Option<Arc<Node>>,
    known: usize,
    max: u32,
    extra: [usize; 3],
    nodes: usize,
}
/// Missing leaves mean provisional one-line labels/rows, not measured names.
#[derive(Default, Clone)]
pub(super) struct Index {
    root: Option<Arc<Node>>,
    pub len: usize,
}
impl Index {
    fn new(len: usize) -> Self {
        Self { root: None, len }
    }
    pub fn known(&self) -> usize {
        self.root.as_ref().map_or(0, |n| n.known)
    }
    pub fn max(&self) -> u32 {
        self.root.as_ref().map_or(0, |n| n.max)
    }
    pub fn value(&self, index: usize) -> u32 {
        self.range_max(index..index.saturating_add(1))
    }
    pub fn range_max(&self, range: Range<usize>) -> u32 {
        fn visit(node: &Option<Arc<Node>>, first: usize, last: usize, range: &Range<usize>) -> u32 {
            let Some(node) = node else { return 0 };
            if range.start >= last || range.end <= first {
                return 0;
            }
            if range.start <= first && range.end >= last {
                return node.max;
            }
            let mid = first + (last - first) / 2;
            visit(&node.left, first, mid, range).max(visit(&node.right, mid, last, range))
        }
        visit(&self.root, 0, self.len, &range)
    }
    fn first_unknown(&self, range: Range<usize>) -> Option<usize> {
        fn visit(
            node: &Option<Arc<Node>>,
            first: usize,
            last: usize,
            range: &Range<usize>,
        ) -> Option<usize> {
            if first >= last
                || range.start >= last
                || range.end <= first
                || node.as_ref().is_some_and(|n| n.known == last - first)
            {
                return None;
            }
            let Some(node) = node else {
                return Some(first.max(range.start));
            };
            let mid = first + (last - first) / 2;
            visit(&node.left, first, mid, range).or_else(|| visit(&node.right, mid, last, range))
        }
        visit(&self.root, 0, self.len, &range)
    }
    pub fn resolved(&self, range: Range<usize>) -> bool {
        self.first_unknown(range).is_none()
    }
    pub fn set(&mut self, index: usize, value: u32) {
        fn write(
            node: &mut Option<Arc<Node>>,
            first: usize,
            last: usize,
            index: usize,
            value: u32,
        ) {
            let node = Arc::make_mut(node.get_or_insert_with(|| Arc::new(Node::default())));
            if last - first == 1 {
                node.known = 1;
                node.nodes = 1;
                node.max = value;
                node.extra = std::array::from_fn(|i| usize::from(value == i as u32 + 2));
                return;
            }
            let mid = first + (last - first) / 2;
            if index < mid {
                write(&mut node.left, first, mid, index, value)
            } else {
                write(&mut node.right, mid, last, index, value)
            }
            node.known = node.left.as_ref().map_or(0, |n| n.known)
                + node.right.as_ref().map_or(0, |n| n.known);
            node.max = node
                .left
                .as_ref()
                .map_or(0, |n| n.max)
                .max(node.right.as_ref().map_or(0, |n| n.max));
            node.nodes = 1
                + node.left.as_ref().map_or(0, |n| n.nodes)
                + node.right.as_ref().map_or(0, |n| n.nodes);
            node.extra = std::array::from_fn(|i| {
                node.left.as_ref().map_or(0, |n| n.extra[i])
                    + node.right.as_ref().map_or(0, |n| n.extra[i])
            });
        }
        if index < self.len && value != self.value(index) {
            write(&mut self.root, 0, self.len, index, value)
        }
    }
    fn height(node: &Option<Arc<Node>>, len: usize, base: i32, extra: [i32; 3]) -> i64 {
        len as i64 * i64::from(base)
            + node.as_ref().map_or(0, |n| {
                (0..3)
                    .map(|i| n.extra[i] as i64 * i64::from(extra[i]))
                    .sum::<i64>()
            })
    }
    pub fn prefix(&self, rows: usize, base: i32, extra: [i32; 3]) -> i64 {
        fn visit(
            node: &Option<Arc<Node>>,
            first: usize,
            last: usize,
            end: usize,
            base: i32,
            extra: [i32; 3],
        ) -> i64 {
            if end <= first {
                return 0;
            }
            if end >= last {
                return Index::height(node, last - first, base, extra);
            }
            let Some(node) = node else {
                return (end - first) as i64 * i64::from(base);
            };
            let mid = first + (last - first) / 2;
            visit(&node.left, first, mid, end, base, extra)
                + visit(&node.right, mid, last, end, base, extra)
        }
        visit(&self.root, 0, self.len, rows.min(self.len), base, extra)
    }
    pub fn row_at(&self, y: i64, base: i32, extra: [i32; 3]) -> usize {
        let (mut node, mut first, mut last, mut y) = (&self.root, 0, self.len, y.max(0));
        while last.saturating_sub(first) > 1 {
            let Some(branch) = node else {
                return (first + (y / base.max(1) as i64) as usize).min(self.len.saturating_sub(1));
            };
            let mid = first + (last - first) / 2;
            let left_height = Self::height(&branch.left, mid - first, base, extra);
            if y < left_height {
                node = &branch.left;
                last = mid
            } else {
                node = &branch.right;
                first = mid;
                y -= left_height
            }
        }
        first
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    identity: usize,
    len: usize,
    generation: u64,
    format: Format,
    columns: usize,
    streaming: bool,
}
#[derive(Clone)]
struct Request {
    ticket: u64,
    key: Key,
    entries: Option<Arc<Vec<Entry>>>,
    identity: Weak<Vec<Entry>>,
    visible_names: Vec<(usize, String)>,
}
pub(super) struct Snapshot {
    pub ticket: u64,
    pub names: Index,
    pub rows: Index,
    pub columns: usize,
    pub complete: bool,
    pub failed: bool,
}
struct Jobs {
    request: Option<Request>,
    priority: Vec<Range<usize>>,
    ready: Option<Arc<Snapshot>>,
}
struct Shared {
    jobs: Mutex<Jobs>,
    wake: Condvar,
    ticket: AtomicU64,
    active: AtomicBool,
    stop: AtomicBool,
    owner: AtomicUsize,
    // Also used by the source-level regression; no timer or polling worker.
    measured: AtomicU64,
    sleeping: AtomicBool,
}
pub(super) struct Metrics {
    shared: Arc<Shared>,
    key: Option<Key>,
    started: bool,
}
impl Default for Metrics {
    fn default() -> Self {
        Self {
            shared: Arc::new(Shared {
                jobs: Mutex::new(Jobs {
                    request: None,
                    priority: Vec::new(),
                    ready: None,
                }),
                wake: Condvar::new(),
                ticket: AtomicU64::new(0),
                active: AtomicBool::new(false),
                stop: AtomicBool::new(false),
                owner: AtomicUsize::new(0),
                measured: AtomicU64::new(0),
                sleeping: AtomicBool::new(true),
            }),
            key: None,
            started: false,
        }
    }
}
impl Drop for Metrics {
    fn drop(&mut self) {
        let _jobs = self.shared.jobs.lock().unwrap();
        self.shared.stop.store(true, Ordering::Release);
        self.shared.wake.notify_one();
        // No join on the UI: the current GDI call finishes, then the worker
        // releases its font/DC, entry snapshots, caches and persistent trees.
    }
}
impl Metrics {
    pub fn matches(&self, format: &Format) -> bool {
        self.key.as_ref().is_some_and(|k| &k.format == format)
    }
    pub fn owner(&self, owner: HWND) {
        self.shared.owner.store(owner.0 as usize, Ordering::Relaxed)
    }
    pub fn cancel(&mut self) {
        self.key = None;
        self.shared.ticket.fetch_add(1, Ordering::AcqRel);
        self.shared.wake.notify_one();
    }
    pub fn pause(&self) {
        let _jobs = self.shared.jobs.lock().unwrap();
        self.shared.active.store(false, Ordering::Release);
    }
    pub fn request(
        &mut self,
        entries: &Arc<Vec<Entry>>,
        generation: u64,
        format: Format,
        columns: usize,
        priority: Vec<Range<usize>>,
    ) -> (u64, bool) {
        self.request_source(entries, generation, format, columns, priority, false)
    }
    pub fn request_streaming(
        &mut self,
        entries: &Arc<Vec<Entry>>,
        generation: u64,
        format: Format,
        columns: usize,
        priority: Vec<Range<usize>>,
    ) -> (u64, bool) {
        self.request_source(entries, generation, format, columns, priority, true)
    }
    fn request_source(
        &mut self,
        entries: &Arc<Vec<Entry>>,
        generation: u64,
        format: Format,
        columns: usize,
        priority: Vec<Range<usize>>,
        streaming: bool,
    ) -> (u64, bool) {
        let columns = if format.width == 0 { 1 } else { columns.max(1) };
        let key = Key {
            identity: Arc::as_ptr(entries) as usize,
            len: entries.len(),
            generation,
            format,
            columns,
            streaming,
        };
        let changed = self.key.as_ref() != Some(&key);
        let priority: Vec<_> = priority
            .into_iter()
            .take(3)
            .map(|r| {
                r.start.min(entries.len())
                    ..r.end.min(r.start.saturating_add(2048)).min(entries.len())
            })
            .collect();
        let mut jobs = self.shared.jobs.lock().unwrap();
        if changed || (streaming && jobs.priority != priority) {
            let ticket = if changed {
                self.shared.ticket.fetch_add(1, Ordering::AcqRel) + 1
            } else {
                self.shared.ticket.load(Ordering::Acquire)
            };
            let mut visible_names = Vec::new();
            let mut bytes = 0;
            if streaming {
                // Holding a full Arc during Arc::make_mut append would clone
                // every existing Entry on the UI. Own a bounded name packet
                // until enumeration/search settles instead.
                'names: for range in &priority {
                    for index in range.clone() {
                        if visible_names.iter().any(|(i, _)| *i == index) {
                            continue;
                        }
                        let name = &entries[index].label;
                        if visible_names.len() >= 256 || bytes + name.len() > 256 * 1024 {
                            break 'names;
                        }
                        bytes += name.len();
                        visible_names.push((index, name.clone()));
                    }
                }
                visible_names.sort_unstable_by_key(|(i, _)| *i);
            }
            jobs.request = Some(Request {
                ticket,
                key: key.clone(),
                // Only the worker upgrades the weak source. Superseding a
                // pending request must not destroy a 100k-entry Arc on the UI.
                entries: None,
                identity: Arc::downgrade(entries),
                visible_names,
            });
            self.key = Some(key);
        }
        // A viewport/destination change coalesces into one bounded priority list.
        jobs.priority = priority;
        self.shared.active.store(true, Ordering::Release);
        self.shared.wake.notify_one();
        drop(jobs);
        if !self.started {
            let shared = self.shared.clone();
            self.started = thread::Builder::new()
                .name("filename geometry".into())
                .spawn(move || worker(shared))
                .is_ok();
        }
        (self.shared.ticket.load(Ordering::Acquire), changed)
    }
    pub fn take(&self, ticket: u64) -> Option<Arc<Snapshot>> {
        let mut jobs = self.shared.jobs.lock().unwrap();
        // Leave stale snapshots for the worker to reclaim, including their trees.
        if jobs.ready.as_ref().is_some_and(|s| s.ticket == ticket) {
            jobs.ready.take()
        } else {
            None
        }
    }
}

struct Cache {
    entries: Weak<Vec<Entry>>,
    generation: u64,
    format: Format,
    names: Index,
}
struct Task {
    request: Request,
    names: Index,
    rows: Index,
    scan: usize,
    failed: bool,
    force_publish: bool,
}
impl Task {
    fn new(mut request: Request, cache: &mut Vec<Cache>) -> Self {
        if !request.key.streaming {
            request.entries = request.identity.upgrade();
        }
        let failed = !request.key.streaming && request.entries.is_none();
        let names = cache
            .iter()
            .position(|c| {
                c.entries.as_ptr() as usize == request.key.identity
                    && c.generation == request.key.generation
                    && c.format == request.key.format
            })
            .map(|i| cache.remove(i).names)
            .unwrap_or_else(|| Index::new(request.key.len));
        let rows = Index::new(request.key.len.div_ceil(request.key.columns));
        Self {
            request,
            names,
            rows,
            scan: 0,
            failed,
            force_publish: true,
        }
    }
    fn remember(&self, cache: &mut Vec<Cache>) {
        cache.push(Cache {
            entries: self.request.identity.clone(),
            generation: self.request.key.generation,
            format: self.request.key.format.clone(),
            names: self.names.clone(),
        });
        cache.retain(|c| c.entries.strong_count() > 0);
        // Bound retained metric roots by count and a conservative full-tree estimate.
        while cache.len() > CACHE_KEYS
            || (cache
                .iter()
                .map(|c| {
                    c.names.root.as_ref().map_or(0, |n| n.nodes).saturating_mul(
                        std::mem::size_of::<Node>() + 2 * std::mem::size_of::<usize>(),
                    )
                })
                .sum::<usize>()
                > CACHE_BYTES)
        {
            cache.remove(0);
        }
    }
    fn update_row(&mut self, index: usize) {
        let columns = self.request.key.columns;
        let row = index / columns;
        self.rows.set(
            row,
            self.names
                .range_max(row * columns..((row + 1) * columns).min(self.names.len))
                .max(1),
        );
    }
    fn complete(&self) -> bool {
        !self.failed
            && !self.request.key.streaming
            && self.names.known() == self.names.len
            && (self.request.key.format.width == 0 || self.rows.known() == self.rows.len)
    }
    fn pending(&self) -> bool {
        if self.failed {
            return false;
        }
        if !self.request.key.streaming {
            return !self.complete();
        }
        self.request
            .visible_names
            .iter()
            .any(|(index, _)| self.names.value(*index) == 0)
    }
}

struct Gdi {
    dc: HDC,
    font: HFONT,
    old: HGDIOBJ,
    format: Format,
    scratch: Vec<u16>,
}
impl Gdi {
    unsafe fn new(format: Format) -> Option<Self> {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let font = CreateFontIndirectW(&format.font.logical());
        if font.is_invalid() {
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, font.into());
        Some(Self {
            dc,
            font,
            old,
            format,
            scratch: Vec::new(),
        })
    }
    unsafe fn measure(&mut self, name: &str) -> Option<u32> {
        self.scratch.clear();
        self.scratch.extend(name.encode_utf16());
        if self.scratch.is_empty() {
            return Some(if self.format.width > 0 { 1 } else { 4 });
        }
        let mut rect = RECT {
            right: self.format.width,
            ..Default::default()
        };
        let flags = if self.format.width > 0 {
            DT_CENTER | DT_WORDBREAK | DT_EDITCONTROL
        } else {
            DT_SINGLELINE
        };
        if DrawTextW(
            self.dc,
            &mut self.scratch,
            &mut rect,
            DT_CALCRECT | DT_NOPREFIX | flags,
        ) == 0
        {
            return None;
        }
        let scale = f32::from_bits(self.format.scale);
        Some(if self.format.width > 0 {
            let line = (15.0 * scale).round().max(1.) as i32;
            ((rect.bottom + line - 1) / line).clamp(1, 4) as u32
        } else {
            ((rect.right as f32 / scale).ceil() as u32).saturating_add(4)
        })
    }
}
impl Drop for Gdi {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.font.into());
            DeleteDC(self.dc);
        }
    }
}

fn publish(shared: &Shared, task: &Task, retained: &mut Vec<Arc<Snapshot>>) {
    // The worker retains every UI lease until that lease is released. Large
    // obsolete persistent trees are consequently destroyed on this thread.
    retained.retain(|s| Arc::strong_count(s) > 1);
    let snapshot = Arc::new(Snapshot {
        ticket: task.request.ticket,
        names: task.names.clone(),
        rows: task.rows.clone(),
        columns: task.request.key.columns,
        complete: task.complete(),
        failed: task.failed,
    });
    retained.push(snapshot.clone());
    let (old, notify) = {
        let mut jobs = shared.jobs.lock().unwrap();
        if shared.ticket.load(Ordering::Acquire) != task.request.ticket {
            return;
        }
        let notify = jobs
            .ready
            .as_ref()
            .is_none_or(|s| s.ticket != task.request.ticket);
        (jobs.ready.replace(snapshot), notify)
    };
    drop(old);
    if notify && shared.active.load(Ordering::Acquire) {
        let owner = shared.owner.load(Ordering::Relaxed);
        if owner != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(owner as _)),
                    crate::WM_APP_FILES_MEDIA,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}
fn worker(shared: Arc<Shared>) {
    unsafe {
        // Font fallback/shaping may contend inside GDI. Yield scheduling priority
        // to the interactive thread while still finishing the exact corpus.
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentThread() -> isize;
            fn SetThreadPriority(thread: isize, priority: i32) -> i32;
        }
        let _ = SetThreadPriority(GetCurrentThread(), -1);
    }
    let mut task: Option<Task> = None;
    let mut cache = Vec::new();
    let mut retained = Vec::new();
    let mut gdi: Option<Gdi> = None;
    let mut published = Instant::now() - PUBLISH;
    'run: loop {
        let priority = {
            let mut jobs = shared.jobs.lock().unwrap();
            loop {
                if shared.stop.load(Ordering::Acquire) {
                    break 'run;
                }
                if shared.active.load(Ordering::Acquire) {
                    if let Some(request) = jobs.request.take() {
                        drop(jobs);
                        if task.as_ref().is_some_and(|t| {
                            t.request.key == request.key && t.request.ticket == request.ticket
                        }) {
                            let old = task.as_mut().unwrap();
                            old.request = request;
                            old.force_publish = true;
                        } else {
                            if let Some(old) = task.take() {
                                old.remember(&mut cache)
                            }
                            task = Some(Task::new(request, &mut cache));
                        }
                        if gdi
                            .as_ref()
                            .is_none_or(|g| g.format != task.as_ref().unwrap().request.key.format)
                        {
                            gdi = unsafe {
                                Gdi::new(task.as_ref().unwrap().request.key.format.clone())
                            };
                        }
                        published = Instant::now() - PUBLISH;
                        jobs = shared.jobs.lock().unwrap();
                    }
                    if task.as_ref().is_some_and(|t| {
                        t.request.ticket == shared.ticket.load(Ordering::Acquire)
                            && (t.pending() || t.force_publish)
                    }) {
                        break;
                    }
                }
                shared.sleeping.store(true, Ordering::Release);
                jobs = shared.wake.wait(jobs).unwrap();
            }
            shared.sleeping.store(false, Ordering::Release);
            jobs.priority.clone()
        };
        let current = task.as_mut().unwrap();
        let started = Instant::now();
        let mut work = 0;
        loop {
            if current.failed {
                break;
            }
            if shared.stop.load(Ordering::Acquire) {
                break 'run;
            }
            if shared.ticket.load(Ordering::Acquire) != current.request.ticket
                || !shared.active.load(Ordering::Acquire)
            {
                break;
            }
            if current.request.key.format.width > 0 {
                let columns = current.request.key.columns;
                if let Some(row) = priority.iter().find_map(|r| {
                    current
                        .rows
                        .first_unknown(r.start / columns..r.end.div_ceil(columns))
                }) {
                    current.update_row(row * columns);
                    work += 1;
                    if work >= 64 || started.elapsed() >= SLICE {
                        break;
                    }
                    continue;
                }
            }
            let next = if current.request.key.streaming {
                current
                    .request
                    .visible_names
                    .iter()
                    .find_map(|(i, _)| (current.names.value(*i) == 0).then_some(*i))
            } else {
                priority
                    .iter()
                    .find_map(|r| current.names.first_unknown(r.clone()))
                    .or_else(|| current.names.first_unknown(current.scan..current.names.len))
            };
            if let Some(index) = next {
                let name = if let Some(entries) = &current.request.entries {
                    &entries[index].label
                } else {
                    &current.request.visible_names[current
                        .request
                        .visible_names
                        .binary_search_by_key(&index, |(i, _)| *i)
                        .unwrap()]
                    .1
                };
                let value = gdi.as_mut().and_then(|g| unsafe { g.measure(name) });
                let Some(value) = value else {
                    current.failed = true;
                    break;
                };
                current.names.set(index, value);
                if index == current.scan {
                    current.scan += 1;
                }
                if current.request.key.format.width > 0 {
                    current.update_row(index);
                }
                shared.measured.fetch_add(1, Ordering::Relaxed);
            } else if !current.request.key.streaming
                && current.request.key.format.width > 0
                && current.rows.known() < current.rows.len
            {
                // Regroup cached measurements on the worker after a width/column
                // change. No UI prefix array or full name scan is needed.
                let columns = current.request.key.columns;
                let row = priority
                    .iter()
                    .find_map(|r| {
                        current
                            .rows
                            .first_unknown(r.start / columns..r.end.div_ceil(columns))
                    })
                    .or_else(|| current.rows.first_unknown(0..current.rows.len))
                    .unwrap();
                current.update_row(row * columns);
            } else {
                break;
            }
            work += 1;
            if work >= 64 || started.elapsed() >= SLICE {
                break;
            }
        }
        if current.force_publish
            || published.elapsed() >= PUBLISH
            || !current.pending()
            || current.failed
        {
            publish(&shared, current, &mut retained);
            published = Instant::now();
            current.force_publish = false;
        }
    }
    // Leave no large ready result in Shared if this thread exits before the
    // UI drops its last Shared reference. Reclaim its roots on this thread.
    let (request, ready) = {
        let mut jobs = shared.jobs.lock().unwrap();
        (jobs.request.take(), jobs.ready.take())
    };
    drop(request);
    drop(ready);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entries(count: usize) -> Arc<Vec<Entry>> {
        Arc::new(
            (0..count)
                .map(|i| Entry {
                    path: format!("{i}.txt").into(),
                    name: format!("Документ 東京 unspaced_File_Name_Number_{i:06}.txt"),
                    label: format!("Документ 東京 unspaced_File_Name_Number_{i:06}.txt"),
                    is_dir: false,
                    attributes: 0,
                    size: 0,
                    modified: 0,
                    created: 0,
                    metadata: Default::default(),
                })
                .collect(),
        )
    }
    fn format(width: i32) -> Format {
        unsafe {
            let font = crate::paint::font(12, false, false);
            let key = Font::from_handle(font);
            DeleteObject(font.into());
            Format {
                font: key,
                dpi: 96,
                scale: 1f32.to_bits(),
                width,
            }
        }
    }
    fn settled(metrics: &Metrics, ticket: u64) -> Arc<Snapshot> {
        let start = Instant::now();
        loop {
            if let Some(snapshot) = metrics.take(ticket) {
                if snapshot.complete {
                    return snapshot;
                }
                assert!(!snapshot.failed);
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "measurement timeout"
            );
            thread::sleep(Duration::from_millis(2));
        }
    }
    #[test]
    fn navigation_cancels_stale_snapshots_and_idle_worker_really_sleeps() {
        let large = entries(100_000);
        let small = entries(3);
        let mut metrics = Metrics::default();
        let (old, _) = metrics.request(&large, 0, format(60), 10, vec![0..100]);
        let (new, _) = metrics.request(&small, 1, format(60), 1, vec![0..3]);
        assert_ne!(old, new);
        let result = settled(&metrics, new);
        assert_eq!(result.names.len, 3);
        assert_eq!(result.names.known(), 3);
        assert!(metrics.take(old).is_none());
        let before = metrics.shared.measured.load(Ordering::Acquire);
        metrics.cancel();
        let (third, _) = metrics.request(&small, 2, format(60), 1, vec![0..3]);
        assert!(metrics.take(new).is_none());
        settled(&metrics, third);
        assert_eq!(metrics.shared.measured.load(Ordering::Acquire) - before, 3);
        metrics.pause();
        thread::sleep(Duration::from_millis(20));
        let before = metrics.shared.measured.load(Ordering::Acquire);
        thread::sleep(Duration::from_millis(60));
        assert_eq!(metrics.shared.measured.load(Ordering::Acquire), before);
        assert!(metrics.shared.sleeping.load(Ordering::Acquire));
    }
    #[test]
    fn streaming_and_settled_geometry_measure_labels_and_reject_old_policy() {
        let original = "Document.this_is_a_long_registered_extension_that_stays_in_the_real_name";
        let entries = Arc::new(vec![Entry {
            path: original.into(),
            name: original.into(),
            label: "Doc".into(),
            is_dir: false,
            attributes: 0,
            size: 0,
            modified: 0,
            created: 0,
            metadata: Default::default(),
        }]);
        let mut metrics = Metrics::default();
        let (streamed, _) = metrics.request_streaming(&entries, 0, format(60), 1, vec![0..1]);
        let start = Instant::now();
        loop {
            if let Some(snapshot) = metrics.take(streamed) {
                if snapshot.names.known() == 1 {
                    assert_eq!(snapshot.names.value(0), 1);
                    assert!(!snapshot.complete);
                    break;
                }
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(2));
        }
        let (settled_ticket, _) = metrics.request(&entries, 0, format(60), 1, vec![0..1]);
        assert_eq!(settled(&metrics, settled_ticket).names.value(0), 1);
        let (list_ticket, _) = metrics.request(&entries, 0, format(0), 1, vec![0..1]);
        let short_width = settled(&metrics, list_ticket).names.value(0);
        assert!(short_width > 4 && short_width < 80);
        assert_eq!(entries[0].name, original);
        assert_eq!(entries[0].path, std::path::Path::new(original));

        // A policy/association refresh invalidates the generation before old
        // cached label metrics can be adopted for an otherwise identical item.
        let mut expanded = entries.as_ref().clone();
        expanded[0].label = original.into();
        let expanded = Arc::new(expanded);
        let (new_ticket, _) = metrics.request(&expanded, 1, format(60), 1, vec![0..1]);
        assert_ne!(new_ticket, settled_ticket);
        assert!(metrics.take(settled_ticket).is_none());
        assert!(settled(&metrics, new_ticket).names.value(0) > 1);
        let (wide_ticket, _) = metrics.request(&expanded, 1, format(0), 1, vec![0..1]);
        assert!(settled(&metrics, wide_ticket).names.value(0) > short_width);
    }
    #[test]
    fn distant_visible_names_precede_the_sequential_scan() {
        let entries = entries(100_000);
        let mut metrics = Metrics::default();
        let (ticket, _) = metrics.request(&entries, 0, format(60), 8, vec![99_992..100_000]);
        let start = Instant::now();
        loop {
            if let Some(snapshot) = metrics.take(ticket) {
                if snapshot.names.value(99_999) > 0 {
                    assert!(snapshot.names.known() < 100_000);
                    break;
                }
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(2));
        }
        metrics.pause();
    }
    #[test]
    fn width_font_cache_survives_column_regrouping_without_gdi_remeasurement() {
        let entries = entries(30);
        let mut metrics = Metrics::default();
        let (ticket, _) = metrics.request(&entries, 0, format(60), 10, vec![0..30]);
        settled(&metrics, ticket);
        let (ticket, _) = metrics.request(&entries, 0, format(91), 10, vec![0..30]);
        settled(&metrics, ticket);
        let before = metrics.shared.measured.load(Ordering::Acquire);
        let (ticket, _) = metrics.request(&entries, 0, format(60), 7, vec![21..30]);
        let result = settled(&metrics, ticket);
        assert_eq!(result.columns, 7);
        assert_eq!(result.rows.len, 5);
        assert_eq!(metrics.shared.measured.load(Ordering::Acquire), before);
        for row in 0..5 {
            assert_eq!(
                result.rows.value(row),
                result.names.range_max(row * 7..((row + 1) * 7).min(30))
            );
        }
    }
    #[test]
    fn effective_width_dpi_and_font_changes_reject_the_old_ticket() {
        let entries = entries(8);
        let mut metrics = Metrics::default();
        let (mut old, _) = metrics.request(&entries, 0, format(60), 2, vec![0..8]);
        settled(&metrics, old);
        let mut formats = vec![format(90), format(90), format(90)];
        formats[1].dpi = 144;
        formats[1].scale = 1.5f32.to_bits();
        formats[2].font.height -= 1;
        for format in formats {
            let (new, changed) = metrics.request(&entries, 0, format, 2, vec![0..8]);
            assert!(changed);
            assert_ne!(old, new);
            assert!(metrics.take(old).is_none());
            assert_eq!(settled(&metrics, new).names.known(), 8);
            old = new;
        }
    }
    #[test]
    fn mutable_stream_owns_bounded_visible_names_without_cloning_the_model_on_append() {
        let mut entries = entries(100_000);
        let mut metrics = Metrics::default();
        let name_allocation = entries[0].name.as_ptr();
        let (ticket, _) =
            metrics.request_streaming(&entries, 0, format(60), 10, vec![99_990..100_000, 0..3000]);
        assert_eq!(
            Arc::strong_count(&entries),
            1,
            "stream must not retain a strong model reference"
        );
        let appended = entries[0].clone();
        Arc::make_mut(&mut entries).push(appended);
        assert_eq!(
            entries[0].name.as_ptr(),
            name_allocation,
            "append moved the Vec without cloning its names"
        );
        let start = Instant::now();
        loop {
            if let Some(snapshot) = metrics.take(ticket) {
                if snapshot.names.value(99_999) > 0 {
                    assert!(!snapshot.complete);
                    assert!(snapshot.names.known() <= 256);
                    break;
                }
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(2));
        }
    }
    #[test]
    fn persistent_rows_match_flat_prefixes_and_keep_old_snapshots() {
        let mut rows = Index::new(100_003);
        let old = rows.clone();
        let (base, extra) = (69, [15, 30, 45]);
        for i in [0, 4, 999, 50_000, 100_002] {
            rows.set(i, 4);
        }
        for i in [0, 1, 5, 1000, 50_001, 100_003] {
            let changed = [0, 4, 999, 50_000, 100_002]
                .iter()
                .filter(|&&r| r < i)
                .count();
            assert_eq!(
                rows.prefix(i, base, extra),
                i as i64 * 69 + changed as i64 * 45
            );
            assert_eq!(old.prefix(i, base, extra), i as i64 * 69);
        }
        for i in [0, 1, 4, 5, 999, 50_000, 100_002] {
            let y = rows.prefix(i, base, extra);
            assert_eq!(rows.row_at(y, base, extra), i);
            assert_eq!(
                rows.row_at(rows.prefix(i + 1, base, extra) - 1, base, extra),
                i
            );
        }
    }
    #[test]
    fn index_range_max_does_not_mix_adjacent_rows() {
        let mut names = Index::new(100_000);
        names.set(42, 4);
        names.set(43, 2);
        names.set(90_000, 3);
        assert_eq!(names.range_max(40..42), 0);
        assert_eq!(names.range_max(42..44), 4);
        assert_eq!(names.range_max(43..44), 2);
        assert_eq!(names.known(), 3);
    }
}
