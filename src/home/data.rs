use super::*;
use std::collections::HashMap;
use std::{os::windows::fs::MetadataExt, path::Path};
use windows::Win32::System::{Com::*, Time::SystemTimeToTzSpecificLocalTime, Variant::*};

pub struct Entry {
    pub name: String,
    pub path: String,
    pub location: String,
    pub date: String,
    pub folder: bool,
    pub pinned: bool,
    pub shared: bool,
    pub image: Option<preview::Bitmap>,
    image_key: Option<ImageKey>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct ImageKey {
    path: String,
    modified: std::time::SystemTime,
    size: u64,
    folder: bool,
    scale: u32,
    icons_only: bool,
}

impl Entry {
    fn same_content(&self, other: &Self) -> bool {
        self.name == other.name
            && self.path == other.path
            && self.location == other.location
            && self.date == other.date
            && self.folder == other.folder
            && self.pinned == other.pinned
            && self.shared == other.shared
    }
}

// The STA transfers exclusive ownership of unselected GDI bitmaps. No Shell
// interfaces or DCs leave the thread that created them.
unsafe impl Send for Entry {}

unsafe fn accessed(item: &FolderItem2) -> String {
    let Ok(mut value) = item.ExtendedProperty(&BSTR::from("System.DateAccessed")) else {
        return String::new();
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    let valid = value.Anonymous.Anonymous.vt == VT_DATE
        && VariantTimeToSystemTime(value.Anonymous.Anonymous.Anonymous.date, &mut utc) != 0;
    let _ = VariantClear(&mut value);
    if !valid
        || utc.wYear < 1602
        || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err()
    {
        return String::new();
    }
    format!(
        "{:02}.{:02}.{} {:02}:{:02}",
        local.wDay, local.wMonth, local.wYear, local.wHour, local.wMinute
    )
}

fn roots() -> Vec<(String, String)> {
    [
        "Personal",
        "Downloads",
        "My Pictures",
        "My Music",
        "My Video",
        "Desktop",
        "Profile",
    ]
    .into_iter()
    .filter_map(|id| {
        let item = location::item(&format!("shell:{id}"))?;
        Some((
            location::name(&item, SIGDN_FILESYSPATH)?,
            location::name(&item, SIGDN_NORMALDISPLAY)?,
        ))
    })
    .collect()
}

fn folder_label(path: &str, folder: bool, roots: &[(String, String)]) -> String {
    if folder && roots.iter().any(|(p, _)| p.eq_ignore_ascii_case(path)) {
        return "Хранится локально".into();
    }
    let Some(parent) = Path::new(path).parent() else {
        return String::new();
    };
    for (root, name) in roots {
        if let Ok(tail) = parent.strip_prefix(root) {
            return Path::new(name)
                .join(tail)
                .to_string_lossy()
                .trim_end_matches('\\')
                .to_owned();
        }
    }
    let Some(drive) = parent.ancestors().last() else {
        return String::new();
    };
    if let Some(name) = location::item(&drive.to_string_lossy())
        .and_then(|i| location::name(&i, SIGDN_NORMALDISPLAY))
    {
        return Path::new(&name)
            .join(parent.strip_prefix(drive).unwrap_or(parent))
            .to_string_lossy()
            .trim_end_matches('\\')
            .to_owned();
    }
    parent.to_string_lossy().into_owned()
}

unsafe fn load(scale: f32, settings: options::Settings) -> Result<Vec<Entry>> {
    let app: IShellDispatch = CoCreateInstance(&Shell, None, CLSCTX_INPROC_SERVER)?;
    let roots = roots();
    let mut entries = Vec::new();
    let mut extensions = options::ExtensionCache::default();
    for (ns, shared) in [
        (HOME, false),
        ("::{18F546F6-B34B-4B30-B4C6-5E88BED8BD84}", true),
    ] {
        let items = app
            .NameSpace(&VARIANT::from(format!("shell:{ns}").as_str()))
            .and_then(|f| f.Items());
        if shared && items.is_err() {
            continue;
        }
        let items = items?;
        for i in 0..items.Count()? {
            let Ok(item) = items
                .Item(&VARIANT::from(i))
                .and_then(|i| i.cast::<FolderItem2>())
            else {
                continue;
            };
            let (Ok(name), Ok(path)) = (item.Name(), item.Path()) else {
                continue;
            };
            let path = path.to_string();
            if path.is_empty() {
                continue;
            }
            // This worker-only metadata probe also replaces Path::is_file's
            // probe. Missing/unreadable stamps deliberately disable reuse.
            let metadata = std::fs::metadata(&path).ok();
            if metadata
                .as_ref()
                .is_some_and(|m| !settings.accepts(m.file_attributes()))
            {
                continue;
            }
            let folder = item.IsFolder().unwrap_or_default().as_bool()
                && !metadata.as_ref().is_some_and(|metadata| metadata.is_file());
            let label = if folder {
                name.to_string()
            } else {
                let real_name = Path::new(&path)
                    .file_name()
                    .map(|n| n.to_string_lossy())
                    .unwrap_or_default();
                settings
                    .display_name(&real_name, false, extensions.resolve(&real_name))
                    .to_owned()
            };
            let image_key = metadata.and_then(|metadata| {
                Some(ImageKey {
                    path: path.to_ascii_lowercase(),
                    modified: metadata.modified().ok()?,
                    size: metadata.len(),
                    folder,
                    scale: scale.to_bits(),
                    icons_only: settings.enabled(options::Key::IconsOnly),
                })
            });
            let pinned = item
                .ExtendedProperty(&BSTR::from("System.Home.IsPinned"))
                .is_ok_and(|mut v| {
                    let result = VariantToBooleanWithDefault(&v, false).as_bool();
                    let _ = VariantClear(&mut v);
                    result
                });
            entries.push(Entry {
                name: label,
                location: folder_label(&path, folder, &roots),
                path,
                folder,
                pinned,
                shared,
                image: None,
                image_key,
                date: if folder {
                    String::new()
                } else {
                    accessed(&item)
                },
            });
        }
    }
    entries.sort_by(|a, b| match (a.folder, b.folder) {
        (true, true) => b.pinned.cmp(&a.pinned).then_with(|| {
            if a.pinned {
                std::cmp::Ordering::Equal
            } else {
                StrCmpLogicalW(&HSTRING::from(&a.name), &HSTRING::from(&b.name)).cmp(&0)
            }
        }),
        _ => b.folder.cmp(&a.folder),
    });
    Ok(entries)
}

enum Update {
    Snapshot(Result<Vec<Entry>>),
    Images(Vec<(usize, preview::Bitmap)>),
    Finished,
}

// As with Entry, ownership of each unselected bitmap moves to the UI thread.
unsafe impl Send for Update {}

#[derive(Default)]
pub struct Library {
    pub entries: Vec<Entry>,
    pub loaded: bool,
    pub art: std::collections::HashMap<(usize, bool, i32), Option<preview::Bitmap>>,
    pending: Option<std::sync::mpsc::Receiver<Update>>,
    refresh: Option<(HWND, f32)>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    icons_only: bool,
}

impl Drop for Library {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
    }
}

pub const READY: u32 = WM_APP + 44;
#[cfg(test)]
mod options_tests {
    use super::*;
    #[test]
    fn switching_image_policy_cannot_reuse_a_home_thumbnail_as_an_icon() {
        let mut key = ImageKey {
            path: "owned.png".into(),
            modified: std::time::SystemTime::UNIX_EPOCH,
            size: 42,
            folder: false,
            scale: 1f32.to_bits(),
            icons_only: false,
        };
        let mut images = HashMap::new();
        images.insert(key.clone(), 1usize);
        key.icons_only = true;
        assert!(!images.contains_key(&key));
        key.icons_only = false;
        assert_eq!(images.get(&key), Some(&1));
        let mut library = Library::default();
        let (tx, rx) = std::sync::mpsc::sync_channel(2);
        library.pending = Some(rx);
        library.entries.push(Entry {
            name: "owned.png".into(),
            path: "owned.png".into(),
            location: String::new(),
            date: String::new(),
            folder: false,
            pinned: false,
            shared: false,
            image: Some(preview::Bitmap(HBITMAP::default())),
            image_key: Some(key),
        });
        let stop = library.stop.clone();
        library.set_icons_only(true);
        assert!(stop.load(std::sync::atomic::Ordering::Acquire));
        assert!(tx.try_send(Update::Finished).is_err());
        assert_eq!(library.entries[0].path, "owned.png");
        assert!(library.entries[0].image.is_none());
        assert!(!library.loaded);
    }
}
impl Library {
    fn set_icons_only(&mut self, icons_only: bool) {
        if self.icons_only == icons_only {
            return;
        }
        self.icons_only = icons_only;
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        self.pending = None;
        self.refresh = None;
        self.loaded = false;
        for entry in &mut self.entries {
            entry.image = None;
        }
    }
    pub fn invalidate_options(&mut self, h: HWND, scale: f32) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        self.set_icons_only(preferences::snapshot().enabled(options::Key::IconsOnly));
        // Disconnect the old generation; an in-flight Shell call cannot publish
        // stale labels or hidden items into the next snapshot.
        self.pending = None;
        self.refresh = None;
        // Retain the last snapshot until its replacement arrives, including
        // image ownership and the pages' path-based selection/scroll anchors.
        self.loaded = false;
        self.request(h, scale);
    }
    pub fn request(&mut self, h: HWND, scale: f32) {
        let settings = preferences::snapshot();
        self.set_icons_only(settings.enabled(options::Key::IconsOnly));
        if self.pending.is_some() {
            // A refresh may follow a Shell change while the current snapshot is
            // still loading. Keep the latest request for a fresh pass afterward.
            self.refresh = Some((h, scale));
            return;
        }
        // At most two batches can wait for the UI. One STA performs enumeration
        // and image extraction, including when refreshes arrive during a load.
        let (tx, rx) = std::sync::mpsc::sync_channel(2);
        self.pending = Some(rx);
        // Transfer only keys for images the UI actually owns. Counts preserve
        // duplicate paths across Shell groups without duplicating HBITMAPs.
        let mut known_images = HashMap::<ImageKey, usize>::new();
        for entry in &self.entries {
            if let Some(key) = entry.image_key.as_ref().filter(|_| entry.image.is_some()) {
                *known_images.entry(key.clone()).or_default() += 1;
            }
        }
        let owner = h.0 as usize;
        self.stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = self.stop.clone();
        std::thread::spawn(move || unsafe {
            let publish = |update| {
                if stop.load(std::sync::atomic::Ordering::Acquire) {
                    return false;
                }
                if tx.send(update).is_err() {
                    return false;
                }
                let _ = PostMessageW(Some(HWND(owner as _)), READY, WPARAM(0), LPARAM(0));
                true
            };
            if let Err(error) = OleInitialize(None) {
                publish(Update::Snapshot(Err(error)));
                publish(Update::Finished);
                return;
            }
            (|| {
                let entries = match load(scale, settings) {
                    Ok(entries) => entries,
                    Err(error) => {
                        publish(Update::Snapshot(Err(error)));
                        return;
                    }
                };
                // Keep only image requests on the worker; publish the complete,
                // sorted Shell metadata before any potentially slow GetImage.
                let requests: Vec<_> = entries
                    .iter()
                    .enumerate()
                    .filter_map(|(index, entry)| {
                        if let Some(count) = entry
                            .image_key
                            .as_ref()
                            .and_then(|key| known_images.get_mut(key))
                            .filter(|count| **count > 0)
                        {
                            *count -= 1;
                            return None;
                        }
                        Some((index, entry.path.clone(), entry.folder))
                    })
                    .collect();
                if !publish(Update::Snapshot(Ok(entries))) {
                    return;
                }
                let mut images = Vec::with_capacity(8);
                let mut first_image = true;
                let mut last_publish = std::time::Instant::now();
                for (index, path, folder) in requests {
                    if stop.load(std::sync::atomic::Ordering::Acquire) {
                        return;
                    }
                    let size = (if folder { 48. } else { 32. } * scale).round() as i32;
                    let icon = folder || settings.enabled(options::Key::IconsOnly);
                    diagnostics::trace(format!(
                        "Home media extract: icons_only={icon} path={path}"
                    ));
                    let image = location::item(&path)
                        .and_then(|item| item.cast::<IShellItemImageFactory>().ok())
                        .and_then(|factory| {
                            factory
                                .GetImage(
                                    SIZE { cx: size, cy: size },
                                    if icon {
                                        SIIGBF_ICONONLY
                                    } else {
                                        SIIGBF_RESIZETOFIT
                                    },
                                )
                                .ok()
                        })
                        .map(preview::Bitmap);
                    if let Some(image) = image {
                        images.push((index, image));
                    }
                    // Publish the first image promptly, then amortize wakeups.
                    if !images.is_empty()
                        && (first_image
                            || images.len() == 8
                            || last_publish.elapsed() >= std::time::Duration::from_millis(40))
                    {
                        if !publish(Update::Images(std::mem::replace(
                            &mut images,
                            Vec::with_capacity(8),
                        ))) {
                            return;
                        }
                        first_image = false;
                        last_publish = std::time::Instant::now();
                    }
                }
                if !images.is_empty() {
                    publish(Update::Images(images));
                }
            })();
            OleUninitialize();
            publish(Update::Finished);
        });
    }
    /// Whether published metadata, image availability, or loaded state changed.
    /// Callers can avoid repainting unchanged periodic Shell snapshots.
    pub fn receive(&mut self) -> bool {
        let Some(rx) = self.pending.as_ref() else {
            return false;
        };
        let mut changed = false;
        let mut finished = false;
        // Bound the work per window message even if extraction keeps pace with
        // the consumer. Every published update posts its own READY message.
        for _ in 0..4 {
            match rx.try_recv() {
                Ok(Update::Snapshot(Ok(mut data))) => {
                    changed |= !self.loaded
                        || self.entries.len() != data.len()
                        || self
                            .entries
                            .iter()
                            .zip(&data)
                            .any(|(old, new)| !old.same_content(new));
                    let image_presence: Vec<_> = self
                        .entries
                        .iter()
                        .map(|entry| entry.image.is_some())
                        .collect();
                    let mut images = HashMap::<ImageKey, Vec<preview::Bitmap>>::new();
                    for entry in &mut self.entries {
                        if let Some(key) = entry.image_key.as_ref() {
                            if let Some(image) = entry.image.take() {
                                images.entry(key.clone()).or_default().push(image);
                            }
                        }
                    }
                    for entry in &mut data {
                        entry.image = entry
                            .image_key
                            .as_ref()
                            .and_then(|key| images.get_mut(key))
                            .and_then(Vec::pop);
                    }
                    // Compare availability after moving ownership; no bitmap is
                    // cloned, and invalidated/removed images are dropped here.
                    changed |= image_presence
                        .iter()
                        .zip(&data)
                        .any(|(present, entry)| *present != entry.image.is_some());
                    self.entries = data;
                    self.loaded = true;
                }
                Ok(Update::Images(images)) => {
                    for (index, image) in images {
                        if let Some(entry) = self.entries.get_mut(index) {
                            entry.image = Some(image);
                            changed = true;
                        }
                    }
                }
                Ok(Update::Snapshot(Err(_))) => {}
                Ok(Update::Finished) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
            }
        }
        if !finished {
            return changed;
        }
        self.pending = None;
        if let Some((h, scale)) = self.refresh.take() {
            self.request(h, scale);
        }
        changed
    }
}

// Use the artwork shipped with the local Windows theme, including any updates.
pub unsafe fn illustration(section: usize, dark: bool, size: i32) -> Option<preview::Bitmap> {
    use resvg::{tiny_skia, usvg};
    let theme = if dark { "dark" } else { "light" };
    let kind = ["Recent", "Favorites", "Shared"][section];
    let file=Path::new(&std::env::var_os("SystemRoot")?).join(format!(r"SystemApps\MicrosoftWindows.Client.FileExp_cw5n1h2txyewy\FileExplorerExtensions\Assets\images\contrast-standard\theme-{theme}\Home.EmptyStateNo{kind}.svg"));
    let svg = usvg::Tree::from_data(
        &std::fs::read(file).ok()?,
        &usvg::Options::default(),
        &usvg::Resolvers::default(),
    )
    .ok()?;
    let mut image = tiny_skia::Pixmap::new(size as u32, size as u32)?;
    let factor = size as f32 / svg.size().width();
    resvg::render(
        &svg,
        tiny_skia::Transform::from_scale(factor, factor),
        &mut image.as_mut(),
    );
    for pixel in image.data_mut().chunks_exact_mut(4) {
        pixel.swap(0, 2)
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
    std::ptr::copy_nonoverlapping(image.data().as_ptr(), bits.cast(), image.data().len());
    Some(preview::Bitmap(bitmap))
}
