//! Visible-row media only. Shell icon/thumbnail extraction stays on one lazy STA.
use super::model::Entry;
use crate::{preview::Bitmap, sidebar::Icon};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    mem::size_of,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{Interface, HSTRING},
    Win32::{
        Foundation::{HWND, LPARAM, SIZE, WPARAM},
        Graphics::Gdi::*,
        Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY,
        System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

#[derive(Clone)]
struct Request {
    key: String,
    path: String,
    attributes: u32,
    edge: i32,
    thumbnail: bool,
}
struct Image {
    request: Request,
    bitmap: Option<Bitmap>,
    icon: Icon,
}
struct Cached {
    image: Image,
    used: u64,
    bytes: usize,
    loaded: Instant,
}
#[derive(Default)]
struct Jobs {
    pending: VecDeque<Request>,
    active: HashSet<String>,
    stop: bool,
}
#[derive(Default)]
struct Shared {
    jobs: Mutex<Jobs>,
    wake: Condvar,
    owner: AtomicUsize,
    notified: AtomicBool,
}
pub struct Media {
    shared: Arc<Shared>,
    rx: mpsc::Receiver<Image>,
    sender: Option<mpsc::SyncSender<Image>>,
    cache: HashMap<String, Cached>,
    clock: u64,
}
impl Default for Media {
    fn default() -> Self {
        let (tx, rx) = mpsc::sync_channel(8);
        Self {
            shared: Arc::new(Shared::default()),
            rx,
            sender: Some(tx),
            cache: HashMap::new(),
            clock: 0,
        }
    }
}
impl Drop for Media {
    fn drop(&mut self) {
        let mut jobs = self.shared.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.stop = true;
        jobs.pending.clear();
        self.shared.wake.notify_all();
    }
}
impl Media {
    pub fn owner(&self, owner: HWND) {
        self.shared.owner.store(owner.0 as usize, Ordering::Relaxed);
    }
    fn start(&mut self) {
        let Some(tx) = self.sender.take() else {
            return;
        };
        let shared = self.shared.clone();
        let _ = std::thread::Builder::new()
            .name("visible file images".into())
            .spawn(move || unsafe {
                if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                    return;
                }
                loop {
                    let request = {
                        let mut jobs = shared.jobs.lock().unwrap_or_else(|e| e.into_inner());
                        while !jobs.stop && jobs.pending.is_empty() {
                            jobs = shared.wake.wait(jobs).unwrap_or_else(|e| e.into_inner());
                        }
                        if jobs.stop {
                            break;
                        }
                        let request = jobs.pending.pop_front().unwrap();
                        jobs.active.insert(request.key.clone());
                        request
                    };
                    let image = load(request);
                    // A hidden tab may stop painting. A bounded blocking send
                    // sleeps until it becomes visible or its receiver is dropped.
                    if tx.send(image).is_err() {
                        break;
                    }
                    if !shared.notified.swap(true, Ordering::AcqRel) {
                        let owner = shared.owner.load(Ordering::Relaxed);
                        if owner != 0 {
                            let _ = PostMessageW(
                                Some(HWND(owner as _)),
                                super::super::WM_APP_FILES_MEDIA,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
                CoUninitialize();
            });
    }
    fn request(entry: &Entry, edge: i32) -> Request {
        let extension = entry
            .path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        let thumbnail = edge >= 48
            && !entry.is_dir
            && matches!(
                extension.as_str(),
                "png"
                    | "jpg"
                    | "jpeg"
                    | "webp"
                    | "bmp"
                    | "gif"
                    | "tif"
                    | "tiff"
                    | "ico"
                    | "avif"
                    | "heic"
                    | "mp4"
                    | "webm"
                    | "mkv"
                    | "mov"
            );
        let path = entry.path.to_string_lossy().into_owned();
        let personal = entry.is_dir || matches!(extension.as_str(), "exe" | "lnk" | "url" | "ico");
        let key = if thumbnail {
            format!("t:{path}:{}:{}:{edge}", entry.modified, entry.size)
        } else if personal {
            format!("p:{path}:{}:{edge}", entry.modified)
        } else {
            format!("e:{extension}:{edge}")
        };
        Request {
            key,
            path,
            attributes: entry.attributes,
            edge,
            thumbnail,
        }
    }
    pub fn prepare(
        &mut self,
        entries: &[Entry],
        visible: &[(usize, windows::Win32::Foundation::RECT)],
        edge: i32,
    ) {
        self.start();
        self.clock = self.clock.wrapping_add(1);
        self.shared.notified.store(false, Ordering::Release);
        while let Ok(image) = self.rx.try_recv() {
            self.shared
                .jobs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .active
                .remove(&image.request.key);
            let mut object = BITMAP::default();
            let bytes = image.bitmap.as_ref().map_or(1024, |bitmap| unsafe {
                GetObjectW(
                    bitmap.0.into(),
                    size_of::<BITMAP>() as i32,
                    Some((&mut object as *mut BITMAP).cast()),
                );
                (object.bmWidth.unsigned_abs() as usize)
                    .saturating_mul(object.bmHeight.unsigned_abs() as usize)
                    .saturating_mul(4)
            });
            self.cache.insert(
                image.request.key.clone(),
                Cached {
                    image,
                    used: self.clock,
                    bytes,
                    loaded: Instant::now(),
                },
            );
        }
        let requests: Vec<_> = visible
            .iter()
            .filter_map(|(i, _)| entries.get(*i))
            .map(|e| Self::request(e, edge))
            .collect();
        let mut jobs = self.shared.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.pending.clear();
        for request in requests {
            let ready = self.cache.get_mut(&request.key).is_some_and(|cached| {
                cached.used = self.clock;
                cached.image.bitmap.is_some()
                    || !cached.image.icon.0.is_invalid()
                    || cached.loaded.elapsed() < Duration::from_secs(5)
            });
            if !ready
                && !jobs.active.contains(&request.key)
                && !jobs.pending.iter().any(|r| r.key == request.key)
                && jobs.pending.len() < 80
            {
                jobs.pending.push_back(request);
            }
        }
        if !jobs.pending.is_empty() {
            self.shared.wake.notify_one();
        }
        drop(jobs);
        let mut bytes: usize = self.cache.values().map(|c| c.bytes).sum();
        while self.cache.len() > 256 || bytes > 16 * 1024 * 1024 {
            let Some(key) = self
                .cache
                .iter()
                .min_by_key(|(_, c)| c.used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(old) = self.cache.remove(&key) {
                bytes = bytes.saturating_sub(old.bytes);
            }
        }
    }
    pub unsafe fn draw(
        &self,
        dc: HDC,
        source: HDC,
        entry: &Entry,
        edge: i32,
        rect: windows::Win32::Foundation::RECT,
    ) -> bool {
        let key = Self::request(entry, edge).key;
        let Some(cached) = self.cache.get(&key) else {
            return false;
        };
        let image = &cached.image;
        if let Some(bitmap) = &image.bitmap {
            let mut object = BITMAP::default();
            if GetObjectW(
                bitmap.0.into(),
                size_of::<BITMAP>() as i32,
                Some((&mut object as *mut BITMAP).cast()),
            ) == 0
            {
                return false;
            }
            let w = object.bmWidth.max(1);
            let h = object.bmHeight.abs().max(1);
            let scale = ((rect.right - rect.left) as f32 / w as f32)
                .min((rect.bottom - rect.top) as f32 / h as f32)
                .min(1.);
            let dw = (w as f32 * scale) as i32;
            let dh = (h as f32 * scale) as i32;
            let old = SelectObject(source, bitmap.0.into());
            SetStretchBltMode(dc, COLORONCOLOR);
            let result = StretchBlt(
                dc,
                rect.left + (rect.right - rect.left - dw) / 2,
                rect.top + (rect.bottom - rect.top - dh) / 2,
                dw,
                dh,
                Some(source),
                0,
                0,
                w,
                h,
                SRCCOPY,
            )
            .as_bool();
            SelectObject(source, old);
            return result;
        }
        if !image.icon.0.is_invalid() {
            let side = edge.min(rect.right - rect.left).min(rect.bottom - rect.top);
            return DrawIconEx(
                dc,
                rect.left + (rect.right - rect.left - side) / 2,
                rect.top + (rect.bottom - rect.top - side) / 2,
                image.icon.0,
                side,
                side,
                0,
                None,
                DI_NORMAL,
            )
            .is_ok();
        }
        false
    }
}
unsafe fn load(request: Request) -> Image {
    let mut bitmap = None;
    if request.thumbnail {
        if let Ok(item) =
            SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(&request.path), None)
        {
            if let Ok(factory) = item.cast::<IShellItemImageFactory>() {
                let size = SIZE {
                    cx: request.edge,
                    cy: request.edge,
                };
                let cached = factory
                    .GetImage(size, SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY)
                    .ok();
                // Existing cached cloud thumbnails are safe; requesting a decode
                // for an offline placeholder must not hydrate the user's files.
                let offline = request.attributes & (0x1000 | 0x40000 | 0x400000) != 0;
                bitmap = cached
                    .or_else(|| {
                        (!offline)
                            .then(|| {
                                factory
                                    .GetImage(size, SIIGBF_THUMBNAILONLY | SIIGBF_RESIZETOFIT)
                                    .ok()
                            })
                            .flatten()
                    })
                    .map(Bitmap);
            }
        }
    }
    let mut info = SHFILEINFOW::default();
    let mut flags = SHGFI_ICON
        | if request.edge <= 20 {
            SHGFI_SMALLICON
        } else {
            SHGFI_LARGEICON
        };
    let mut path = request.path.clone();
    if request.key.starts_with("e:") {
        flags |= SHGFI_USEFILEATTRIBUTES;
        path = format!(
            "file.{}",
            std::path::Path::new(&request.path)
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
        );
    }
    if bitmap.is_none() {
        SHGetFileInfoW(
            &HSTRING::from(path),
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(
                if request.attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
                    FILE_ATTRIBUTE_DIRECTORY.0
                } else {
                    0x80
                },
            ),
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            flags,
        );
    }
    Image {
        request,
        bitmap,
        icon: Icon(info.hIcon),
    }
}
