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
    generation: usize,
}
struct Image {
    request: Request,
    bitmap: Option<Bitmap>,
    icon: Icon,
    thumbnail: bool,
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
    generation: AtomicUsize,
}
pub struct Media {
    shared: Arc<Shared>,
    rx: mpsc::Receiver<Image>,
    sender: Option<mpsc::SyncSender<Image>>,
    cache: HashMap<String, Cached>,
    clock: u64,
    mode: i32,
    scale: f32,
    icons_only: bool,
    generation: usize,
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
            mode: 0,
            scale: 1.,
            icons_only: false,
            generation: 0,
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
    /// Supply the view context before prepare; request/cache sizes stay physical.
    pub fn set_view(&mut self, mode: i32, scale: f32) {
        self.mode = mode;
        self.scale = scale.max(0.5);
    }
    pub fn set_icons_only(&mut self, icons_only: bool) {
        if self.icons_only == icons_only {
            return;
        }
        self.icons_only = icons_only;
        self.generation = self.generation.wrapping_add(1);
        let mut jobs = self.shared.jobs.lock().unwrap_or_else(|e| e.into_inner());
        self.shared
            .generation
            .store(self.generation, Ordering::Release);
        jobs.pending.clear();
        jobs.active.clear();
        self.cache.clear();
        crate::diagnostics::trace(format!(
            "Files media policy: generation={} icons_only={icons_only}",
            self.generation
        ));
    }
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
                    if request.generation != shared.generation.load(Ordering::Acquire) {
                        continue;
                    }
                    let image = load(request);
                    if image.request.generation != shared.generation.load(Ordering::Acquire) {
                        continue;
                    }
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
    fn request(
        entry: &Entry,
        edge: i32,
        scale: f32,
        icons_only: bool,
        generation: usize,
    ) -> Request {
        let extension = entry
            .path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        let thumbnail = !icons_only
            && edge as f32 > 16. * scale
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
                    | "avi"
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
            generation,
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
            if image.request.generation != self.generation {
                continue;
            }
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
            .map(|e| Self::request(e, edge, self.scale, self.icons_only, self.generation))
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
        let key = Self::request(entry, edge, self.scale, self.icons_only, self.generation).key;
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
            let bounds = image_bounds(rect, edge, w, h, image.thumbnail, self.mode, self.scale);
            let old = SelectObject(source, bitmap.0.into());
            let result = AlphaBlend(
                dc,
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                source,
                0,
                0,
                w,
                h,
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
    crate::diagnostics::trace(format!(
        "Files media extract: generation={} thumbnail={} path={}",
        request.generation, request.thumbnail, request.path
    ));
    let mut bitmap = None;
    let mut thumbnail = false;
    // Icon extraction is also requested at the display resolution. GetImage
    // returns straight-alpha pixels; only premultiplied DIBs cross to the UI.
    let offline = request.attributes & (0x1000 | 0x40000 | 0x400000) != 0;
    if let Ok(item) =
        SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(&request.path), None)
    {
        if let Ok(factory) = item.cast::<IShellItemImageFactory>() {
            if request.thumbnail {
                let size = SIZE {
                    cx: request.edge,
                    cy: request.edge,
                };
                let cached = factory
                    .GetImage(
                        size,
                        SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY | SIIGBF_BIGGERSIZEOK,
                    )
                    .ok()
                    .map(Bitmap);
                // Existing cached cloud thumbnails are safe; requesting a decode
                // for an offline placeholder must not hydrate the user's files.
                // INCACHEONLY may succeed with a smaller cached thumbnail.
                // Upgrade local images when zooming; retain any cached image
                // for offline placeholders instead of causing a decode.
                let sufficient = cached.as_ref().is_some_and(|bitmap| {
                    let mut object = BITMAP::default();
                    GetObjectW(
                        bitmap.0.into(),
                        size_of::<BITMAP>() as i32,
                        Some((&mut object as *mut BITMAP).cast()),
                    );
                    object.bmWidth.max(object.bmHeight.abs()) >= request.edge
                });
                let decoded = if !offline && !sufficient {
                    factory
                        .GetImage(size, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK)
                        .ok()
                        .map(Bitmap)
                } else {
                    None
                };
                bitmap = decoded.or(cached).and_then(|bitmap| premultiplied(&bitmap));
                thumbnail = bitmap.is_some();
            }
            if bitmap.is_none() {
                let flags = SIIGBF_ICONONLY
                    | SIIGBF_RESIZETOFIT
                    | if offline {
                        SIIGBF_MEMORYONLY
                    } else {
                        SIIGBF_BIGGERSIZEOK
                    };
                bitmap = factory
                    .GetImage(
                        SIZE {
                            cx: request.edge,
                            cy: request.edge,
                        },
                        flags,
                    )
                    .ok()
                    .map(Bitmap)
                    .and_then(|bitmap| premultiplied(&bitmap));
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
    if request.key.starts_with("e:") || offline {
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
        thumbnail,
    }
}

fn image_bounds(
    rect: windows::Win32::Foundation::RECT,
    edge: i32,
    width: i32,
    height: i32,
    thumbnail: bool,
    mode: i32,
    scale: f32,
) -> windows::Win32::Foundation::RECT {
    let logical = (edge as f32 / scale).round() as i32;
    let (inset, x, y) = if thumbnail {
        if logical <= 48 {
            (3, 0, 2)
        } else if logical <= 96 {
            (6, 2, 4)
        } else {
            (12, 4, 6)
        }
    } else {
        (0, 0, 0)
    };
    let px = |value: i32| (value as f32 * scale).round() as i32;
    let available = edge.min(rect.right - rect.left).min(rect.bottom - rect.top);
    let side = (available - px(inset)).max(1);
    let longest = width.max(height).max(1);
    let target = side.min(longest);
    let dw = ((i64::from(width) * i64::from(target) / i64::from(longest)) as i32).max(1);
    let dh = ((i64::from(height) * i64::from(target) / i64::from(longest)) as i32).max(1);
    let bottom_aligned = mode == 1 || (mode == 0 && logical > 32);
    let left = rect.left
        + if thumbnail {
            px(x) + (side - dw) / 2
        } else {
            (available - dw) / 2
        };
    let top = rect.top
        + if thumbnail {
            if bottom_aligned {
                px(y) + side - dh
            } else {
                (side - dh) / 2
            }
        } else {
            (available - dh) / 2 + if bottom_aligned { px(2) } else { 0 }
        };
    windows::Win32::Foundation::RECT {
        left,
        top,
        right: left + dw,
        bottom: top + dh,
    }
}

unsafe fn premultiplied(bitmap: &Bitmap) -> Option<Bitmap> {
    let mut object = BITMAP::default();
    if GetObjectW(
        bitmap.0.into(),
        size_of::<BITMAP>() as i32,
        Some((&mut object as *mut BITMAP).cast()),
    ) == 0
    {
        return None;
    }
    let (width, height) = (object.bmWidth, object.bmHeight.checked_abs()?);
    // A faulty provider cannot force an unbounded allocation on this worker.
    if width <= 0 || height <= 0 || width > 4096 || height > 4096 {
        return None;
    }
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let dc = CreateCompatibleDC(None);
    if dc.is_invalid() {
        return None;
    }
    let rows = GetDIBits(
        dc,
        bitmap.0,
        0,
        height as u32,
        Some(pixels.as_mut_ptr().cast()),
        &mut info,
        DIB_RGB_COLORS,
    );
    let _ = DeleteDC(dc);
    if rows != height {
        return None;
    }
    for pixel in pixels.chunks_exact_mut(4) {
        if object.bmBitsPixel < 32 {
            pixel[3] = 255;
        }
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    let mut bits = std::ptr::null_mut();
    let result = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)
        .ok()
        .map(Bitmap)?;
    if bits.is_null() {
        return None;
    }
    std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast(), pixels.len());
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::RECT;

    fn entry(path: &str) -> Entry {
        Entry {
            path: path.into(),
            name: path.into(),
            label: path.into(),
            is_dir: false,
            attributes: 0x80,
            size: 123,
            modified: 456,
            created: 456,
            metadata: Default::default(),
        }
    }

    #[test]
    fn cache_identity_keeps_thumbnail_versions_and_personal_icons_separate() {
        let original = entry("C:/owned/a.png");
        let mut changed = original.clone();
        changed.modified += 1;
        assert_ne!(
            Media::request(&original, 96, 1., false, 0).key,
            Media::request(&changed, 96, 1., false, 0).key
        );
        changed.modified = original.modified;
        changed.size += 1;
        assert_ne!(
            Media::request(&original, 96, 1., false, 0).key,
            Media::request(&changed, 96, 1., false, 0).key
        );
        assert!(Media::request(&original, 17, 1., false, 0).thumbnail);
        assert!(!Media::request(&original, 24, 1.5, false, 0).thumbnail);
        assert_eq!(
            Media::request(&entry("C:/owned/a.txt"), 256, 1., false, 0).key,
            Media::request(&entry("D:/owned/b.txt"), 256, 1., false, 0).key
        );
        assert_ne!(
            Media::request(&entry("C:/owned/a.exe"), 256, 1., false, 0).key,
            Media::request(&entry("D:/owned/b.exe"), 256, 1., false, 0).key
        );
    }

    #[test]
    fn native_thumbnail_placement_preserves_aspect_and_small_source_limits() {
        let rect = RECT {
            left: 10,
            top: 20,
            right: 266,
            bottom: 276,
        };
        assert_eq!(
            image_bounds(rect, 256, 256, 128, true, 1, 1.),
            RECT {
                left: 14,
                top: 148,
                right: 258,
                bottom: 270
            }
        );
        assert_eq!(
            image_bounds(rect, 256, 24, 12, true, 1, 1.),
            RECT {
                left: 124,
                top: 258,
                right: 148,
                bottom: 270
            }
        );
        assert_eq!(
            image_bounds(rect, 256, 256, 256, false, 1, 1.),
            RECT {
                top: 22,
                bottom: 278,
                ..rect
            }
        );
        let small = RECT {
            left: 0,
            top: 0,
            right: 32,
            bottom: 32,
        };
        assert_eq!(
            image_bounds(small, 32, 32, 16, true, 2, 1.),
            RECT {
                left: 0,
                top: 7,
                right: 29,
                bottom: 21
            }
        );
    }

    #[test]
    fn alpha_conversion_copies_the_bitmap_and_premultiplies_once() {
        unsafe {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 2,
                    biHeight: -1,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let input =
                Bitmap(CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap());
            let source = [80u8, 160, 240, 128, 100, 150, 200, 0];
            std::ptr::copy_nonoverlapping(source.as_ptr(), bits.cast(), source.len());
            let converted = premultiplied(&input).unwrap();
            let mut object = BITMAP::default();
            assert_ne!(
                GetObjectW(
                    converted.0.into(),
                    size_of::<BITMAP>() as i32,
                    Some((&mut object as *mut BITMAP).cast())
                ),
                0
            );
            assert_eq!(
                std::slice::from_raw_parts(object.bmBits.cast::<u8>(), 8),
                &[40, 80, 120, 128, 0, 0, 0, 0]
            );
            assert_eq!(std::slice::from_raw_parts(bits.cast::<u8>(), 8), &source);
        }
    }
}

#[cfg(test)]
mod policy_tests {
    use super::*;
    fn entry(name: &str) -> Entry {
        Entry {
            path: name.into(),
            name: name.into(),
            label: name.into(),
            is_dir: false,
            attributes: 0x80,
            size: 42,
            modified: 17,
            created: 17,
            metadata: Default::default(),
        }
    }
    #[test]
    fn icons_only_never_requests_thumbnails_in_any_mode_or_supported_format() {
        for extension in [
            "png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff", "ico", "avif", "heic",
            "mp4", "webm", "mkv", "mov",
        ] {
            let entry = entry(&format!("owned.{extension}"));
            for edge in [16, 32, 48, 96, 256, 512] {
                let icons = Media::request(&entry, edge, 1., true, 3);
                assert!(!icons.thumbnail);
                assert!(!icons.key.starts_with("t:"));
                assert_eq!(icons.generation, 3);
                assert_eq!(
                    Media::request(&entry, edge, 1., false, 4).thumbnail,
                    edge > 16
                );
            }
        }
    }
    #[test]
    fn policy_changes_discard_cached_queued_and_late_images_even_after_switching_back() {
        let mut media = Media::default();
        let tx = media.sender.take().unwrap(); // Exercise completions without starting a Shell STA.
        let entries = vec![entry("owned.png")];
        let old = Media::request(&entries[0], 96, 1., false, 0);
        media
            .shared
            .jobs
            .lock()
            .unwrap()
            .pending
            .push_back(old.clone());
        media
            .shared
            .jobs
            .lock()
            .unwrap()
            .active
            .insert(old.key.clone());
        media.set_icons_only(true);
        assert!(media.shared.jobs.lock().unwrap().pending.is_empty());
        assert!(media.shared.jobs.lock().unwrap().active.is_empty());
        tx.send(Image {
            thumbnail: old.thumbnail,
            request: old.clone(),
            bitmap: None,
            icon: Icon(HICON::default()),
        })
        .unwrap();
        media.prepare(&entries, &[(0, Default::default())], 96);
        assert!(media.cache.is_empty());
        let icons = media
            .shared
            .jobs
            .lock()
            .unwrap()
            .pending
            .front()
            .unwrap()
            .clone();
        assert!(!icons.thumbnail);
        media.set_icons_only(false);
        tx.send(Image {
            thumbnail: icons.thumbnail,
            request: icons,
            bitmap: None,
            icon: Icon(HICON::default()),
        })
        .unwrap();
        tx.send(Image {
            thumbnail: old.thumbnail,
            request: old,
            bitmap: None,
            icon: Icon(HICON::default()),
        })
        .unwrap();
        media.prepare(&entries, &[(0, Default::default())], 96);
        assert!(media.cache.is_empty());
        let pending = media.shared.jobs.lock().unwrap();
        assert!(pending.pending.front().unwrap().thumbnail);
        assert_eq!(pending.pending.front().unwrap().generation, 2);
    }
}
