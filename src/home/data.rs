use super::*;
use std::path::Path;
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

unsafe fn load(scale: f32) -> Result<Vec<Entry>> {
    let app: IShellDispatch = CoCreateInstance(&Shell, None, CLSCTX_INPROC_SERVER)?;
    let roots = roots();
    let mut entries = Vec::new();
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
            let folder =
                item.IsFolder().unwrap_or_default().as_bool() && !Path::new(&path).is_file();
            let pinned = item
                .ExtendedProperty(&BSTR::from("System.Home.IsPinned"))
                .is_ok_and(|mut v| {
                    let result = VariantToBooleanWithDefault(&v, false).as_bool();
                    let _ = VariantClear(&mut v);
                    result
                });
            let size = (if folder { 48. } else { 32. } * scale).round() as i32;
            let image = location::item(&path)
                .and_then(|i| i.cast::<IShellItemImageFactory>().ok())
                .and_then(|factory| {
                    factory
                        .GetImage(
                            SIZE { cx: size, cy: size },
                            if folder {
                                SIIGBF_ICONONLY
                            } else {
                                SIIGBF_RESIZETOFIT
                            },
                        )
                        .ok()
                })
                .map(preview::Bitmap);
            entries.push(Entry {
                name: name.to_string(),
                location: folder_label(&path, folder, &roots),
                path,
                folder,
                pinned,
                shared,
                image,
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

#[derive(Default)]
pub struct Library {
    pub entries: Vec<Entry>,
    pub loaded: bool,
    pub art: std::collections::HashMap<(usize, bool, i32), Option<preview::Bitmap>>,
    pending: Option<std::sync::mpsc::Receiver<Result<Vec<Entry>>>>,
    refresh: Option<(HWND, f32)>,
}

pub const READY: u32 = WM_APP + 44;
impl Library {
    pub fn request(&mut self, h: HWND, scale: f32) {
        if self.pending.is_some() {
            // A refresh may follow a Shell change while the current snapshot is
            // still loading. Keep the latest request for a fresh pass afterward.
            self.refresh = Some((h, scale));
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.pending = Some(rx);
        let owner = h.0 as usize;
        std::thread::spawn(move || unsafe {
            let data = OleInitialize(None).and_then(|_| {
                let result = load(scale);
                OleUninitialize();
                result
            });
            if tx.send(data).is_ok() {
                let _ = PostMessageW(Some(HWND(owner as _)), READY, WPARAM(0), LPARAM(0));
            }
        });
    }
    pub fn receive(&mut self) {
        let Some(rx) = self.pending.as_ref() else {
            return;
        };
        let result = match rx.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            result => result,
        };
        self.pending = None;
        if let Ok(Ok(data)) = result {
            self.entries = data;
            self.loaded = true;
        }
        if let Some((h, scale)) = self.refresh.take() {
            self.request(h, scale);
        }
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
