use std::{
    fs::File,
    io::Read,
    os::windows::fs::MetadataExt,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{w, Interface, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{COLORREF, PROPERTYKEY, RECT, SIZE},
        Graphics::Gdi::*,
        System::Com::{
            CoInitializeEx, CoTaskMemFree, CoUninitialize, StructuredStorage::PropVariantClear,
            COINIT_APARTMENTTHREADED,
        },
        UI::Shell::{PropertiesSystem::*, *},
    },
};

#[derive(Default, PartialEq)]
struct Selection {
    count: u32,
    id: String,
    preview: bool,
}

pub struct Preview {
    selection: Selection,
    name: String,
    rows: Vec<(&'static str, String)>,
    image: Option<Bitmap>,
    text: Option<String>,
    worker: Worker,
    generation: u64,
    path: Option<String>,
    next_stamp: Instant,
}

pub(crate) struct Bitmap(pub HBITMAP);

// A Bitmap exclusively owns its GDI handle. Moving it transfers ownership; the
// worker never selects it into a DC and stops accessing it before publication.
// It is deliberately not Sync: drawing and deletion must never race.
unsafe impl Send for Bitmap {}

#[derive(Default)]
struct Content {
    rows: Vec<(&'static str, String)>,
    image: Option<Bitmap>,
    text: Option<String>,
}

struct Request {
    generation: u64,
    id: String,
    path: Option<String>,
    preview: bool,
    check_stamp: bool,
}

#[derive(Default)]
struct Mailbox {
    pending: Option<Request>,
    completed: Option<(u64, Content)>,
    busy: bool,
    stop: bool,
}

#[derive(Default)]
struct Shared {
    mailbox: Mutex<Mailbox>,
    wake: Condvar,
    generation: AtomicU64,
}

struct Worker {
    shared: Arc<Shared>,
    running: bool,
}

impl Worker {
    fn new() -> Self {
        let shared = Arc::new(Shared::default());
        let thread_shared = shared.clone();
        let running = std::thread::Builder::new()
            .name("shell-preview".into())
            .spawn(move || unsafe {
                // Shell objects are reconstructed and released on this STA;
                // no COM interface or borrowed PIDL crosses the thread boundary.
                let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
                let mut last_stamp = None;
                loop {
                    let request = {
                        let mut mailbox = thread_shared
                            .mailbox
                            .lock()
                            .unwrap_or_else(|p| p.into_inner());
                        while mailbox.pending.is_none() && !mailbox.stop {
                            mailbox = thread_shared
                                .wake
                                .wait(mailbox)
                                .unwrap_or_else(|p| p.into_inner());
                        }
                        if mailbox.stop {
                            break;
                        }
                        mailbox.busy = true;
                        mailbox.pending.take().unwrap()
                    };
                    let current =
                        || thread_shared.generation.load(Ordering::Acquire) == request.generation;
                    let mut result = None;
                    if current() {
                        let stamp = request
                            .path
                            .as_ref()
                            .and_then(|p| std::fs::metadata(p).ok())
                            .map(|m| (m.last_write_time(), m.len()));
                        let identity = (request.id.clone(), request.preview, stamp);
                        if !request.check_stamp || last_stamp.as_ref() != Some(&identity) {
                            if current() {
                                result = Some(load_content(&request, initialized, &current));
                                if current() {
                                    last_stamp = Some(identity);
                                }
                            }
                        }
                    }
                    let mut mailbox = thread_shared
                        .mailbox
                        .lock()
                        .unwrap_or_else(|p| p.into_inner());
                    mailbox.busy = false;
                    if !mailbox.stop && current() {
                        if let Some(content) = result {
                            mailbox.completed = Some((request.generation, content));
                        }
                    }
                }
                if initialized {
                    CoUninitialize();
                }
            })
            .is_ok();
        Self { shared, running }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shared.generation.fetch_add(1, Ordering::AcqRel);
        let mut mailbox = self
            .shared
            .mailbox
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        mailbox.stop = true;
        mailbox.pending = None;
        mailbox.completed = None;
        self.shared.wake.notify_one();
        // Do not join on the UI thread: a third-party Shell provider may block.
        // The sole worker exits and releases its STA after that call returns.
    }
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            selection: Selection::default(),
            name: String::new(),
            rows: Vec::new(),
            image: None,
            text: None,
            worker: Worker::new(),
            generation: 0,
            path: None,
            next_stamp: Instant::now(),
        }
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

unsafe fn shell_string(value: PWSTR) -> String {
    let s = value.to_string().unwrap_or_default();
    CoTaskMemFree(Some(value.0.cast()));
    s
}

pub(crate) unsafe fn property(item: &IShellItem2, name: PCWSTR) -> Option<String> {
    let mut key = PROPERTYKEY::default();
    PSGetPropertyKeyFromName(name, &mut key).ok()?;
    let mut value = item.GetProperty(&key).ok()?;
    let result = PSFormatForDisplayAlloc(&key, &value, PDFF_DEFAULT);
    let _ = PropVariantClear(&mut value);
    let s = shell_string(result.ok()?);
    (!s.is_empty()).then_some(s)
}

fn read_text(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "txt"
            | "log"
            | "md"
            | "csv"
            | "json"
            | "xml"
            | "html"
            | "htm"
            | "css"
            | "js"
            | "ts"
            | "rs"
            | "toml"
            | "ini"
            | "cfg"
            | "yaml"
            | "yml"
            | "py"
            | "c"
            | "h"
            | "cpp"
            | "cs"
            | "java"
            | "ps1"
            | "bat"
            | "sql"
            | "sh"
    ) {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(16384)
        .read_to_end(&mut bytes)
        .ok()?;
    let text = if bytes.starts_with(&[255, 254]) || bytes.starts_with(&[254, 255]) {
        let decode = if bytes[0] == 255 {
            u16::from_le_bytes
        } else {
            u16::from_be_bytes
        };
        String::from_utf16_lossy(
            &bytes[2..]
                .chunks_exact(2)
                .map(|v| decode([v[0], v[1]]))
                .collect::<Vec<_>>(),
        )
    } else {
        String::from_utf8_lossy(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes)).into_owned()
    };
    if text.contains('\0') {
        return None;
    }
    Some(if text.is_empty() {
        "Файл пуст".into()
    } else {
        text
    })
}

unsafe fn load_content(request: &Request, com: bool, current: &impl Fn() -> bool) -> Content {
    let mut content = Content::default();
    if request.preview && current() {
        content.text = request
            .path
            .as_deref()
            .and_then(|p| read_text(Path::new(p)));
    }
    if !current() {
        return content;
    }
    let item = if com {
        SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(&request.id), None).ok()
    } else {
        None
    };
    if let Some(item) = item {
        if content.text.is_none() && current() {
            let side = if request.preview { 512 } else { 256 };
            content.image = item
                .cast::<IShellItemImageFactory>()
                .and_then(|f| f.GetImage(SIZE { cx: side, cy: side }, SIIGBF_RESIZETOFIT))
                .ok()
                .map(Bitmap)
                .filter(|image| {
                    // Some providers ignore the requested size. Retain at most
                    // one 512-square, 32-bit image per mailbox/UI/active load.
                    let mut bm = BITMAP::default();
                    GetObjectW(
                        image.0.into(),
                        std::mem::size_of::<BITMAP>() as i32,
                        Some(std::ptr::addr_of_mut!(bm).cast()),
                    ) != 0
                        && bm.bmWidth > 0
                        && bm.bmWidth <= side
                        && bm.bmHeight.unsigned_abs() > 0
                        && bm.bmHeight.unsigned_abs() <= side as u32
                        && bm.bmPlanes == 1
                        && (1..=32).contains(&bm.bmBitsPixel)
                        && bm.bmWidthBytes > 0
                        && bm.bmWidthBytes <= side * 4
                });
        }
        if let Ok(props) = item.cast::<IShellItem2>() {
            for (label, key) in [
                ("Тип", w!("System.ItemTypeText")),
                ("Размер", w!("System.Size")),
                ("Изменён", w!("System.DateModified")),
                ("Создан", w!("System.DateCreated")),
                ("Разрешение", w!("System.Image.Dimensions")),
            ] {
                if !current() {
                    return content;
                }
                if let Some(value) = property(&props, key) {
                    content
                        .rows
                        .push((label, value.chars().take(2048).collect()));
                }
            }
        }
    }
    if let Some(parent) = request.path.as_deref().and_then(|p| Path::new(p).parent()) {
        content
            .rows
            .push(("Расположение", parent.display().to_string()));
    }
    content
}

impl Preview {
    pub unsafe fn new() -> Self {
        Self::default()
    }

    /// Called from the visible panel's timer on the browser STA.
    pub unsafe fn update(&mut self, browser: &IExplorerBrowser, preview: bool) -> bool {
        let items = browser
            .GetCurrentView::<IFolderView2>()
            .and_then(|v| v.GetSelection(false))
            .ok();
        let count = items.as_ref().and_then(|a| a.GetCount().ok()).unwrap_or(0);
        let item = items
            .filter(|_| count == 1)
            .and_then(|a| a.GetItemAt(0).ok());
        self.refresh(item, count, preview)
    }

    unsafe fn refresh(&mut self, item: Option<IShellItem>, count: u32, preview: bool) -> bool {
        let display = |kind| {
            item.as_ref()?
                .GetDisplayName(kind)
                .ok()
                .map(|p| shell_string(p))
        };
        let path = display(SIGDN_FILESYSPATH);
        let id = path
            .clone()
            .or_else(|| display(SIGDN_DESKTOPABSOLUTEPARSING))
            .or_else(|| display(SIGDN_NORMALDISPLAY))
            .unwrap_or_default();
        let name = display(SIGDN_NORMALDISPLAY).unwrap_or_default();
        self.refresh_path(path, id, name, count, preview)
    }

    pub unsafe fn update_paths(
        &mut self,
        paths: &[std::path::PathBuf],
        label: &str,
        preview: bool,
    ) -> bool {
        let path = (paths.len() == 1).then(|| paths[0].to_string_lossy().into_owned());
        let id = path.clone().unwrap_or_default();
        let name = if paths.len() == 1 {
            label.to_owned()
        } else {
            String::new()
        };
        self.refresh_path(path, id, name, paths.len() as u32, preview)
    }

    unsafe fn refresh_path(
        &mut self,
        path: Option<String>,
        id: String,
        name: String,
        count: u32,
        preview: bool,
    ) -> bool {
        let selection = Selection { count, id, preview };
        let changed = self.selection != selection;
        let label_changed = self.name != name;
        self.name = name;
        if changed {
            self.selection = selection;
            self.path = path;
            self.generation = self.generation.wrapping_add(1);
            self.worker
                .shared
                .generation
                .store(self.generation, Ordering::Release);
            self.rows.clear();
            self.image = None;
            self.text = None;
        }
        let mut dirty = changed || label_changed;
        let mut mailbox = self
            .worker
            .shared
            .mailbox
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some((generation, content)) = mailbox.completed.take() {
            if generation == self.generation {
                self.rows = content.rows;
                self.image = content.image;
                self.text = content.text;
                dirty = true;
            }
        }
        let now = Instant::now();
        let check_stamp = !changed
            && self.path.is_some()
            && now >= self.next_stamp
            && !mailbox.busy
            && mailbox.pending.is_none();
        if changed {
            // Replacing this slot cancels any queued selection, including when
            // the user clears a selection while a provider is still running.
            mailbox.pending = None;
        }
        if self.worker.running
            && self.selection.count == 1
            && !self.selection.id.is_empty()
            && (changed || check_stamp)
        {
            mailbox.pending = Some(Request {
                generation: self.generation,
                id: self.selection.id.clone(),
                path: self.path.clone(),
                preview,
                check_stamp,
            });
            self.next_stamp = now + Duration::from_secs(2);
            self.worker.shared.wake.notify_one();
        }
        dirty
    }

    pub unsafe fn paint(&mut self, dc: HDC, r: RECT, scale: f32, dark: bool, preview: bool) {
        let px = |n: i32| (n as f32 * scale).round() as i32;
        let left = r.left.max(r.right - px(290));
        if left >= r.right || r.top >= r.bottom {
            return;
        }
        let saved = SaveDC(dc);
        if saved == 0 {
            return;
        }
        IntersectClipRect(dc, left, r.top, r.right, r.bottom);
        SetBkMode(dc, TRANSPARENT);
        let (bg, fg, muted, line) = if dark {
            (0x202020, 0xf5f5f5, 0xbcbcbc, 0x414141)
        } else {
            (0xffffff, 0x191919, 0x626262, 0xe5e5e5)
        };
        let fill = |rect: RECT, color| {
            let b = CreateSolidBrush(COLORREF(color));
            FillRect(dc, &rect, b);
            let _ = DeleteObject(b.into());
        };
        fill(RECT { left, ..r }, bg);
        fill(
            RECT {
                left,
                right: left + 1,
                ..r
            },
            line,
        );
        let area = |y, h| RECT {
            left: left + px(18),
            right: r.right - px(18),
            top: r.top + px(y),
            bottom: r.top + px(y + h),
        };
        let draw = |s: &str, mut rect: RECT, size, weight, color, flags| {
            if rect.top >= r.bottom || rect.bottom <= rect.top || s.is_empty() {
                return;
            }
            let font = CreateFontW(
                -px(size),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            );
            let old = SelectObject(dc, font.into());
            SetTextColor(dc, COLORREF(color));
            DrawTextW(
                dc,
                &mut s.encode_utf16().collect::<Vec<_>>(),
                &mut rect,
                flags | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
        };
        let single = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
        let height = ((r.bottom - r.top) as f32 / scale) as i32;
        draw(
            if preview {
                "Просмотр"
            } else {
                "Сведения"
            },
            area(13, 30),
            18,
            600,
            fg,
            single,
        );
        if self.selection.count != 1 || self.name.is_empty() {
            let msg = if self.selection.count > 1 {
                format!("Выбрано объектов: {}", self.selection.count)
            } else if preview {
                "Выберите файл для просмотра".into()
            } else {
                "Выберите объект, чтобы увидеть сведения о нём".into()
            };
            draw(
                &msg,
                area((height / 2 - 20).max(56), 80),
                14,
                400,
                muted,
                DT_CENTER | DT_WORDBREAK,
            );
        } else if let (true, Some(text)) = (preview, &self.text) {
            draw(&self.name, area(52, 26), 15, 600, fg, single);
            fill(area(88, 1), line);
            draw(
                text,
                area(103, height - 119),
                14,
                400,
                fg,
                DT_WORDBREAK | DT_EXPANDTABS | DT_EDITCONTROL,
            );
        } else {
            let h = if preview {
                (height - 162).clamp(64, 420)
            } else {
                (height / 4).clamp(60, 142)
            };
            if let Some(image) = &self.image {
                image.draw(dc, area(56, h));
            } else {
                draw(
                    "Просмотр недоступен",
                    area(56, h),
                    14,
                    400,
                    muted,
                    single | DT_CENTER,
                );
            }
            draw(&self.name, area(70 + h, 28), 16, 600, fg, single);
            fill(area(110 + h, 1), line);
            let mut y = 124 + h;
            for (label, value) in &self.rows {
                draw(label, area(y, 18), 12, 400, muted, single);
                draw(value, area(y + 18, 22), 14, 400, fg, single);
                y += 50;
            }
        }
        let _ = RestoreDC(dc, saved);
    }
}

impl Bitmap {
    pub(crate) unsafe fn draw(&self, dc: HDC, r: RECT) {
        let mut bm = BITMAP::default();
        if GetObjectW(
            self.0.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some(std::ptr::addr_of_mut!(bm).cast()),
        ) == 0
        {
            return;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        if w == 0 || h == 0 || r.right <= r.left {
            return;
        }
        let factor =
            ((r.right - r.left) as f32 / w as f32).min((r.bottom - r.top) as f32 / h as f32);
        let (dw, dh) = (
            (w as f32 * factor).round() as i32,
            (h as f32 * factor).round() as i32,
        );
        let src = CreateCompatibleDC(Some(dc));
        if src.is_invalid() {
            return;
        }
        let old = SelectObject(src, self.0.into());
        let blend = BLENDFUNCTION {
            BlendOp: 0,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: u8::from(bm.bmBitsPixel == 32),
        };
        let _ = AlphaBlend(
            dc,
            r.left + (r.right - r.left - dw) / 2,
            r.top + (r.bottom - r.top - dh) / 2,
            dw,
            dh,
            src,
            0,
            0,
            w,
            h,
            blend,
        );
        SelectObject(src, old);
        let _ = DeleteDC(src);
    }
}
