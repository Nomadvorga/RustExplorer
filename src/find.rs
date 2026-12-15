use super::*;
use std::{
    os::windows::fs::MetadataExt,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, Receiver, TryRecvError},
        Arc,
    },
};
pub struct Search {
    rx: Receiver<PathBuf>,
    stop: Arc<AtomicBool>,
    done: bool,
}
impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
impl Search {
    pub unsafe fn new(view: &Browser, scope: &str, query: &str) -> Result<Self> {
        let mut dirs = vec![PathBuf::from(scope)];
        if scope.starts_with("::") {
            dirs.clear();
            let drives = windows::Win32::Storage::FileSystem::GetLogicalDrives();
            for i in 0..26 {
                if drives & (1 << i) != 0 {
                    dirs.push(format!("{}:\\", (b'A' + i) as char).into());
                }
            }
        }
        view.inner.FillFromObject(None, EBF_NONE)?;
        if dark() {
            if let Ok(host) = view
                .inner
                .GetCurrentView::<IShellView>()
                .and_then(|v| v.GetWindow())
            {
                if let Ok(theme) = GetModuleHandleW(w!("uxtheme.dll")) {
                    if let Some(proc) = GetProcAddress(theme, PCSTR(133 as _)) {
                        let allow: unsafe extern "system" fn(HWND, bool) -> bool =
                            std::mem::transmute(proc);
                        allow(host, true);
                        if let Ok(items) = FindWindowExW(Some(host), None, w!("DirectUIHWND"), None)
                        {
                            allow(items, true);
                            SetWindowTheme(items, w!("DarkMode_ItemsView"), None);
                            SendMessageW(items, WM_THEMECHANGED, None, None);
                        }
                    }
                }
            }
        }
        view.inner.SetEmptyText(w!("Выполняется поиск…"));
        let (tx, rx) = sync_channel(256);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let needle = query.trim_matches('*').to_lowercase();
        std::thread::spawn(move || {
            while let Some(dir) = dirs.pop() {
                if flag.load(Ordering::Relaxed) {
                    return;
                }
                let Ok(entries) = std::fs::read_dir(dir) else {
                    continue;
                };
                for item in entries.flatten() {
                    if flag.load(Ordering::Relaxed) {
                        return;
                    }
                    let Ok(meta) = item.metadata() else { continue };
                    let attr = meta.file_attributes();
                    if attr & 6 != 0 {
                        continue;
                    }
                    if meta.is_dir() && attr & 0x400 == 0 {
                        dirs.push(item.path());
                    }
                    if item
                        .file_name()
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&needle)
                        && tx.send(item.path()).is_err()
                    {
                        return;
                    }
                }
            }
        });
        Ok(Self {
            rx,
            stop,
            done: false,
        })
    }
    pub unsafe fn pump(&mut self, view: &Browser) -> bool {
        let Ok(folder) = view
            .inner
            .GetCurrentView::<IFolderView>()
            .and_then(|v| v.GetFolder::<IResultsFolder>())
        else {
            return false;
        };
        if !self.done {
            for _ in 0..128 {
                match self.rx.try_recv() {
                    Ok(p) => {
                        if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
                            &HSTRING::from(p.as_os_str()),
                            None,
                        ) {
                            folder.AddItem(&item);
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.done = true;
                        view.inner
                            .SetEmptyText(w!("Нет элементов, удовлетворяющих условиям поиска."));
                        break;
                    }
                }
            }
        }
        true
    }
}
