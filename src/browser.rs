use std::{
    cell::{Cell, OnceCell, RefCell},
    ops::Deref,
    rc::Rc,
    time::{Duration, Instant},
};
use windows::{
    core::{Interface, Result, HSTRING},
    Win32::{
        Foundation::{HWND, LPARAM, RECT, S_OK, WPARAM},
        System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER},
        UI::{
            Input::KeyboardAndMouse::SetFocus,
            Shell::*,
            WindowsAndMessaging::{PostMessageW, ShowWindow, MSG, SW_HIDE, SW_SHOWNA, WM_APP},
        },
    },
};

pub const NAVIGATION_CHANGED: u32 = WM_APP + 42;

/// Virtual namespaces still have a Shell host. Filesystem tabs never create
/// one: their model, selection, navigation and rendering live in `files`.
pub struct Host {
    shell: OnceCell<Browser>,
    parent: HWND,
    rect: Cell<RECT>,
    identity: usize,
}

impl Host {
    pub unsafe fn new(parent: HWND, rect: RECT) -> Result<Self> {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
        Ok(Self {
            shell: OnceCell::new(),
            parent,
            rect: Cell::new(rect),
            identity: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        })
    }
    pub fn identity(&self) -> usize {
        self.identity
    }
    pub fn initialized(&self) -> bool {
        self.shell.get().is_some()
    }
    pub unsafe fn unload(&mut self) {
        if let Some(view) = self.shell.take() {
            view.destroy();
        }
    }
    pub unsafe fn navigate(&self, path: &str) -> Result<()> {
        if self.shell.get().is_none() {
            self.shell
                .set(Browser::new(self.parent, self.rect.get())?)
                .ok();
        }
        self.shell.get().unwrap().navigate(path)
    }
    pub unsafe fn resize(&self, rect: RECT) {
        self.rect.set(rect);
        if let Some(view) = self.shell.get() {
            view.resize(rect);
        }
    }
    pub unsafe fn show(&self, visible: bool) {
        if let Some(view) = self.shell.get() {
            view.show(visible);
        }
    }
    pub fn navigation(&self) -> Navigation {
        self.shell
            .get()
            .map_or(Navigation::Complete, Browser::navigation)
    }
    pub fn has_saved_view(&self) -> bool {
        self.shell.get().is_some_and(Browser::has_saved_view)
    }
    pub unsafe fn current(&self) -> Option<(String, String)> {
        self.shell.get().and_then(|v| v.current())
    }
    pub unsafe fn counts(&self) -> (i32, i32) {
        self.shell.get().map_or((0, 0), |v| v.counts())
    }
    pub unsafe fn zoom(&self, delta: i16) -> Result<()> {
        if let Some(view) = self.shell.get() {
            view.zoom(delta)
        } else {
            Ok(())
        }
    }
    pub unsafe fn translate(&self, msg: &MSG) -> bool {
        self.shell.get().is_some_and(|v| v.translate(msg))
    }
    pub unsafe fn focus(&self) {
        if let Some(view) = self.shell.get() {
            view.focus();
        }
    }
    pub unsafe fn destroy(&self) {
        if let Some(view) = self.shell.get() {
            view.destroy();
        }
    }
}

impl Deref for Host {
    type Target = Browser;
    fn deref(&self) -> &Browser {
        self.shell
            .get()
            .expect("a filesystem view must use path-based commands")
    }
}

#[cfg(test)]
mod host_tests {
    use super::*;
    #[test]
    fn filesystem_host_needs_neither_shell_nor_a_window() {
        // No COM initialization, parent window or message loop is present.
        unsafe {
            let host = Host::new(HWND::default(), RECT::default()).unwrap();
            let another = Host::new(HWND::default(), RECT::default()).unwrap();
            assert!(!host.initialized());
            assert_ne!(host.identity(), another.identity());
            assert!(host.current().is_none());
            assert_eq!(host.counts(), (0, 0));
            host.resize(RECT {
                right: 100,
                bottom: 100,
                ..Default::default()
            });
            host.show(true);
            host.destroy();
            assert!(!host.initialized());
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Navigation {
    Pending,
    Complete,
    Failed,
}

// Shell callbacks can run inside BrowseToObject while App is borrowed. Defer
// reading the new folder until the callback has returned to the STA loop.
#[windows_core::implement(IExplorerBrowserEvents)]
struct Events {
    parent: HWND,
    state: Rc<Cell<Navigation>>,
    location: Rc<RefCell<Option<(Instant, (String, String))>>>,
    preferences: Rc<RefCell<crate::folder_view::Current>>,
}
impl Events_Impl {
    fn finish(&self, state: Navigation) -> Result<()> {
        self.state.set(state);
        self.location.borrow_mut().take();
        unsafe { PostMessageW(Some(self.parent), NAVIGATION_CHANGED, WPARAM(0), LPARAM(0)) }
    }
}
impl IExplorerBrowserEvents_Impl for Events_Impl {
    fn OnNavigationPending(&self, _: *const Common::ITEMIDLIST) -> Result<()> {
        if let Ok(mut current) = self.preferences.try_borrow_mut() {
            unsafe {
                current.leaving();
            }
        }
        self.state.set(Navigation::Pending);
        self.location.borrow_mut().take();
        Ok(())
    }
    fn OnViewCreated(&self, _: windows_core::Ref<'_, IShellView>) -> Result<()> {
        Ok(())
    }
    fn OnNavigationComplete(&self, _: *const Common::ITEMIDLIST) -> Result<()> {
        self.finish(Navigation::Complete)
    }
    fn OnNavigationFailed(&self, _: *const Common::ITEMIDLIST) -> Result<()> {
        self.finish(Navigation::Failed)
    }
}

/// Use on the creating STA thread and call destroy before destroying the parent.
pub struct Browser {
    pub inner: IExplorerBrowser,
    window: HWND,
    cookie: u32,
    state: Rc<Cell<Navigation>>,
    location: Rc<RefCell<Option<(Instant, (String, String))>>>,
    preferences: Rc<RefCell<crate::folder_view::Current>>,
}

impl Browser {
    pub unsafe fn new(parent: HWND, rect: RECT) -> Result<Self> {
        let inner: IExplorerBrowser =
            CoCreateInstance(&ExplorerBrowser, None, CLSCTX_INPROC_SERVER)?;
        // Keep the wrapper window stable across navigation and omit EBO_SHOWFRAMES.
        inner.SetOptions(EBO_NOBORDER)?;
        let settings = FOLDERSETTINGS {
            ViewMode: FVM_DETAILS.0 as u32,
            fFlags: (FWF_AUTOARRANGE | FWF_NOHEADERINALLVIEWS).0 as u32,
        };
        inner.Initialize(parent, &rect, Some(&settings))?;
        let window = IUnknown_GetWindow(&inner).inspect_err(|_| {
            let _ = inner.Destroy();
        })?;
        // Let the shell inherit the app theme. Explicit overrides hide selection and header borders.
        let state = Rc::new(Cell::new(Navigation::Complete));
        let location = Rc::new(RefCell::new(None));
        let preferences = Rc::new(RefCell::new(crate::folder_view::Current::default()));
        let events: IExplorerBrowserEvents = Events {
            parent,
            state: state.clone(),
            location: location.clone(),
            preferences: preferences.clone(),
        }
        .into();
        let cookie = inner.Advise(&events).inspect_err(|_| {
            let _ = inner.Destroy();
        })?;
        Ok(Self {
            inner,
            window,
            cookie,
            state,
            location,
            preferences,
        })
    }

    pub unsafe fn resize(&self, r: RECT) {
        let _ = self.inner.SetRect(None, r);
    }

    pub unsafe fn show(&self, visible: bool) {
        let _ = ShowWindow(self.window, if visible { SW_SHOWNA } else { SW_HIDE });
    }

    pub unsafe fn navigate(&self, path: &str) -> Result<()> {
        self.preferences.borrow_mut().remember();
        self.location.borrow_mut().take();
        self.state.set(Navigation::Pending);
        self.browse(path)
            .inspect_err(|_| self.state.set(Navigation::Failed))
    }

    pub fn navigation(&self) -> Navigation {
        self.state.get()
    }

    pub fn has_saved_view(&self) -> bool {
        self.preferences.borrow().restored
    }

    unsafe fn browse(&self, path: &str) -> Result<()> {
        if path.starts_with("search-ms:") || path.starts_with("::{") {
            let mut pidl = std::ptr::null_mut();
            SHParseDisplayName(&HSTRING::from(path), None, &mut pidl, 0, None)?;
            let result = self.inner.BrowseToIDList(pidl, SBSP_SAMEBROWSER);
            CoTaskMemFree(Some(pidl.cast()));
            return result;
        }
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        self.inner.BrowseToObject(&item, SBSP_SAMEBROWSER)
    }

    pub unsafe fn current(&self) -> Option<(String, String)> {
        if self.navigation() == Navigation::Pending {
            return None;
        }
        // Navigation callbacks invalidate immediately. A short TTL still observes
        // external renames without repeatedly resolving PIDLs on the idle timer.
        if let Some((at, location)) = self.location.borrow().as_ref() {
            if at.elapsed() < Duration::from_secs(2) {
                self.preferences.borrow_mut().remember();
                return Some(location.clone());
            }
        }
        let view: IFolderView = self.inner.GetCurrentView().ok()?;
        let folder: IPersistFolder2 = view.GetFolder().ok()?;
        let pidl = folder.GetCurFolder().ok()?;
        let name = |kind| {
            let text = SHGetNameFromIDList(pidl, kind).ok()?;
            let value = text.to_string().ok();
            CoTaskMemFree(Some(text.0.cast()));
            value
        };
        let path = name(SIGDN_DESKTOPABSOLUTEPARSING);
        let display = name(SIGDN_NORMALDISPLAY);
        CoTaskMemFree(Some(pidl.cast()));
        let path = path?;
        let display = display
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| path.clone());
        let result = (path, display);
        if let Ok(current) = view.cast::<IFolderView2>() {
            self.preferences.borrow_mut().sync(&result.0, current);
        }
        *self.location.borrow_mut() = Some((Instant::now(), result.clone()));
        Some(result)
    }

    pub unsafe fn counts(&self) -> (i32, i32) {
        let Ok(view) = self.inner.GetCurrentView::<IFolderView>() else {
            return (0, 0);
        };
        (
            view.ItemCount(SVGIO_ALLVIEW).unwrap_or_default(),
            view.ItemCount(SVGIO_SELECTION).unwrap_or_default(),
        )
    }

    pub unsafe fn zoom(&self, delta: i16) -> Result<()> {
        // Explorer traverses layouts before switching to proportional icon steps.
        const LAYOUTS: [(FOLDERVIEWMODE, i32); 4] = [
            (FVM_CONTENT, 32),
            (FVM_TILE, 48),
            (FVM_DETAILS, 16),
            (FVM_LIST, 16),
        ];
        const SIZES: &[i32] = &[
            16, 18, 20, 22, 23, 25, 27, 29, 31, 33, 35, 38, 41, 44, 47, 50, 54, 58, 62, 67, 72, 77,
            83, 89, 95, 102, 110, 118, 126, 136, 145, 156, 168, 180, 193, 207, 223, 239, 256,
        ];
        let view = self.inner.GetCurrentView::<IFolderView2>()?;
        let (mut mode, mut size) = (FVM_AUTO, 0);
        view.GetViewModeAndIconSize(&mut mode, &mut size)?;
        let up = delta > 0;
        let next = if let Some(index) = LAYOUTS.iter().position(|(m, _)| *m == mode) {
            if up {
                LAYOUTS
                    .get(index + 1)
                    .copied()
                    .unwrap_or((FVM_SMALLICON, 16))
            } else {
                LAYOUTS[index.saturating_sub(1)]
            }
        } else {
            let size = if up {
                SIZES.iter().copied().find(|&v| v > size).unwrap_or(256)
            } else if size <= 20 {
                size - 1
            } else {
                SIZES
                    .iter()
                    .rev()
                    .copied()
                    .find(|&v| v < size)
                    .unwrap_or(16)
            };
            match size {
                ..=15 => (FVM_LIST, 16),
                16..=31 => (FVM_SMALLICON, size),
                _ => (FVM_ICON, size),
            }
        };
        if delta != 0 && next != (mode, size) {
            view.SetViewModeAndIconSize(next.0, next.1)?;
        }
        Ok(())
    }

    pub unsafe fn translate(&self, msg: &MSG) -> bool {
        self.inner
            .GetCurrentView::<IShellView>()
            .is_ok_and(|view| view.TranslateAccelerator(msg) == S_OK)
    }

    pub unsafe fn focus(&self) {
        if let Ok(view) = self.inner.GetCurrentView::<IShellView>() {
            let _ = view.UIActivate(SVUIA_ACTIVATE_FOCUS.0 as u32);
            if let Ok(hwnd) = view.GetWindow() {
                let _ = SetFocus(Some(hwnd));
            }
        }
    }

    pub unsafe fn destroy(&self) {
        self.preferences.borrow_mut().leaving();
        let _ = self.inner.Unadvise(self.cookie);
        let _ = self.inner.Destroy();
    }
}
