//! Application hooks for Folder Options. Modal UI always runs outside `with`.
use crate::{
    options::{self, Capabilities, Key, Settings, Store},
    with, App,
};
use std::{
    cell::Cell,
    sync::{LazyLock, RwLock},
};
use windows::{
    core::{w, Result},
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
};

static SNAPSHOT: LazyLock<RwLock<Settings>> = LazyLock::new(|| RwLock::new(Settings::default()));
static CHANGED: LazyLock<u32> =
    LazyLock::new(|| unsafe { RegisterWindowMessageW(w!("RustExplorer.Options.Changed.1")) });
pub const ASSOCIATIONS: u32 = WM_APP + 70;
pub struct AssociationObserver(u32);
impl Drop for AssociationObserver {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                windows::Win32::UI::Shell::SHChangeNotifyDeregister(self.0);
            }
        }
    }
}
pub unsafe fn observe_associations(owner: HWND) -> AssociationObserver {
    use windows::Win32::UI::Shell::*;
    let entry = SHChangeNotifyEntry {
        pidl: std::ptr::null_mut(),
        fRecursive: false.into(),
    };
    AssociationObserver(SHChangeNotifyRegister(
        owner,
        SHCNRF_ShellLevel,
        SHCNE_ASSOCCHANGED.0 as i32,
        ASSOCIATIONS,
        1,
        &entry,
    ))
}
thread_local! { static OPEN: Cell<bool> = const { Cell::new(false) }; }
struct Modal;
impl Drop for Modal {
    fn drop(&mut self) {
        OPEN.with(|open| open.set(false));
    }
}

pub fn changed_message() -> u32 {
    *CHANGED
}
pub fn snapshot() -> Settings {
    *SNAPSHOT.read().unwrap_or_else(|e| e.into_inner())
}
pub fn capabilities() -> Capabilities {
    Capabilities::default().with(&[
        Key::ShowHidden,
        Key::ShowProtected,
        Key::HideExtensions,
        Key::SearchSystemFolders,
        Key::Compact,
        Key::ItemCheckboxes,
        Key::IconsOnly,
        Key::Startup,
        Key::FullPathTitle,
    ])
}

pub fn initialize() -> Result<(Store, Settings)> {
    let store = match std::env::var("RE_OPTIONS_TEST_ID") {
        Ok(id) => Store::isolated_for_test(&id)?,
        Err(_) => Store::default(),
    };
    let settings = store.load().unwrap_or_else(|e| {
        crate::diagnostics::trace(format!("Options: saved state could not be loaded: {e}"));
        Settings::from_windows()
    });
    *SNAPSHOT.write().unwrap_or_else(|e| e.into_inner()) = settings;
    Ok((store, settings))
}

pub unsafe fn open(owner: HWND) -> Result<()> {
    if OPEN.with(|open| open.replace(true)) {
        return Ok(());
    }
    let _modal = Modal;
    let Some(store) = with(|a| {
        a.files_pause();
        a.hide_tip();
        a.options_store.clone()
    }) else {
        return Ok(());
    };
    options::show(owner, &store, capabilities(), &mut |settings, _| {
        with(|a| a.apply_options(settings));
        if changed_message() != 0 {
            let _ = PostMessageW(
                Some(HWND_BROADCAST),
                changed_message(),
                WPARAM(0),
                LPARAM(0),
            );
        }
    })?;
    Ok(())
}

pub unsafe fn reload() {
    let Some(store) = with(|a| a.options_store.clone()) else {
        return;
    };
    if let Ok(settings) = store.load() {
        with(|a| a.apply_options(settings));
    }
}

impl App {
    pub(crate) unsafe fn apply_options(&mut self, settings: Settings) {
        if self.files_pointer_active() {
            self.pending_options = Some(settings);
            return;
        }
        let before = self.settings;
        let associations = std::mem::take(&mut self.pending_associations);
        if before == settings && !associations {
            return;
        }
        self.settings = settings;
        *SNAPSHOT.write().unwrap_or_else(|e| e.into_inner()) = settings;
        self.caption();
        let visibility = [Key::ShowHidden, Key::ShowProtected]
            .iter()
            .any(|k| before.value(*k) != settings.value(*k));
        let labels = associations
            || before.value(Key::HideExtensions) != settings.value(Key::HideExtensions);
        let search = visibility
            || before.value(Key::SearchSystemFolders) != settings.value(Key::SearchSystemFolders);
        let media = before.value(Key::IconsOnly) != settings.value(Key::IconsOnly);
        for tab in &mut self.tabs {
            let searching = tab.results.is_some();
            if let Some(files) = &mut tab.files {
                files.page.set_settings(settings);
                files.model.set_settings(settings);
            }
            if (searching && (search || labels)) || (!searching && (visibility || labels)) {
                if let Some(files) = &mut tab.files {
                    tab.results.take();
                    files.apply_settings(self.h, settings, searching);
                    if searching {
                        tab.results =
                            Some(crate::find::Search::start(&tab.scope, &tab.query, settings));
                    }
                }
            }
        }
        if let Some(paths) = self.side.set_settings(settings) {
            if let Some(worker) = &self.side_refresh {
                let _ = worker.send(Some(paths));
            }
        }
        if visibility || labels || media {
            if self.tabs.iter().any(|t| t.is_home()) {
                self.library.invalidate_options(self.h, self.scale);
            }
            if self.tabs.iter().any(|t| t.is_gallery()) {
                self.gallery_library.invalidate_options(self.h);
            }
        }
        self.hide_tip();
        self.hits.retain(|(_, id)| !id.starts_with("file:"));
        if search || labels {
            SetTimer(Some(self.h), 3, 16, None);
        }
        crate::home::accessibility::retire();
        self.tick();
        self.redraw();
    }
}
