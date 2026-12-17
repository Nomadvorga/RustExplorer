//! OLE transfers use temporary Windows file objects, without a Shell list.
use std::{cell::RefCell, os::windows::ffi::OsStrExt, path::PathBuf};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        System::{Com::*, Memory::*, Ole::*, SystemServices::*},
        UI::Shell::*,
    },
};

type Resolve = unsafe fn(HWND, POINT) -> Option<PathBuf>;

struct Ids(Vec<*mut Common::ITEMIDLIST>);
impl Drop for Ids {
    fn drop(&mut self) {
        for id in &self.0 {
            unsafe { CoTaskMemFree(Some((*id).cast())) };
        }
    }
}

pub unsafe fn data_object(paths: &[PathBuf]) -> Result<IDataObject> {
    if paths.is_empty() {
        return Err(Error::from_hresult(E_INVALIDARG));
    }
    let mut ids = Ids(Vec::with_capacity(paths.len()));
    for path in paths {
        let mut id = std::ptr::null_mut();
        let name: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut id, 0, None)?;
        ids.0.push(id);
    }
    let children: Vec<_> = ids.0.iter().map(|id| id.cast_const()).collect();
    // The filesystem folder supplies the native data object, including the
    // formats Windows uses to offer shortcut creation on a right-button drop.
    // Absolute PIDLs remain desktop-relative for a cross-folder selection.
    let native = if paths.iter().all(|path| path.parent() == paths[0].parent()) {
        SHBindToParent::<IShellFolder>(children[0], None).and_then(|parent| {
            let relative: Vec<_> = children
                .iter()
                .map(|id| ILFindLastID(*id).cast_const())
                .collect();
            parent.GetUIObjectOf::<IDataObject>(HWND::default(), &relative, None)
        })
    } else {
        SHGetDesktopFolder()?.GetUIObjectOf::<IDataObject>(HWND::default(), &children, None)
    };
    let data =
        native.or_else(|_| SHCreateDataObject(None, Some(&children), None::<&IDataObject>))?;
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    };
    if data.QueryGetData(&format).is_ok() {
        return Ok(data);
    }
    // The generic fallback provides CIDA but does not render CF_HDROP.
    // Supply Unicode paths for applications that accept file drops without
    // understanding Shell ID lists.
    let mut names = Vec::new();
    for path in paths {
        names.extend(path.as_os_str().encode_wide());
        names.push(0);
    }
    names.push(0);
    let header = DROPFILES {
        pFiles: std::mem::size_of::<DROPFILES>() as u32,
        fWide: true.into(),
        ..Default::default()
    };
    let storage = GlobalAlloc(
        GMEM_MOVEABLE,
        std::mem::size_of::<DROPFILES>() + names.len() * 2,
    )?;
    let memory = GlobalLock(storage);
    if memory.is_null() {
        let _ = GlobalFree(Some(storage));
        return Err(Error::from_win32());
    }
    std::ptr::copy_nonoverlapping(
        (&header as *const DROPFILES).cast::<u8>(),
        memory.cast(),
        std::mem::size_of::<DROPFILES>(),
    );
    std::ptr::copy_nonoverlapping(
        names.as_ptr(),
        memory
            .cast::<u8>()
            .add(std::mem::size_of::<DROPFILES>())
            .cast(),
        names.len(),
    );
    let _ = GlobalUnlock(storage);
    let mut medium = STGMEDIUM {
        tymed: TYMED_HGLOBAL.0 as u32,
        u: STGMEDIUM_0 { hGlobal: storage },
        ..Default::default()
    };
    if let Err(error) = data.SetData(&format, &medium, true) {
        ReleaseStgMedium(&mut medium);
        return Err(error);
    }
    Ok(data)
}

#[implement(IDropSource)]
struct Source {
    button: MODIFIERKEYS_FLAGS,
}
impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if !keys.contains(self.button) {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }
    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

pub unsafe fn begin(
    owner: HWND,
    paths: &[PathBuf],
    point: POINT,
    right: bool,
) -> Result<DROPEFFECT> {
    crate::diagnostics::trace(format!("Files: drag source begin right={right} {paths:?}"));
    let data = data_object(paths)?;
    if let Ok(helper) =
        CoCreateInstance::<_, IDragSourceHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER)
    {
        let _ = helper.InitializeFromWindow(Some(owner), Some(&point), &data);
    }
    let source: IDropSource = Source {
        button: if right { MK_RBUTTON } else { MK_LBUTTON },
    }
    .into();
    let mut effect = DROPEFFECT_NONE;
    let result = DoDragDrop(
        &data,
        &source,
        DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK,
        &mut effect,
    );
    crate::diagnostics::trace(format!(
        "Files: drag source complete result={result:?}, effect={}",
        effect.0
    ));
    if result == DRAGDROP_S_CANCEL {
        return Ok(DROPEFFECT_NONE);
    }
    result.ok()?;
    Ok(effect)
}

struct Active {
    path: PathBuf,
    target: IDropTarget,
    keys: MODIFIERKEYS_FLAGS,
}
#[implement(IDropTarget)]
struct Target {
    owner: HWND,
    resolve: Resolve,
    data: RefCell<Option<IDataObject>>,
    active: RefCell<Option<Active>>,
    helper: Option<IDropTargetHelper>,
}
impl Target {
    unsafe fn destination(&self, point: &POINTL) -> Option<PathBuf> {
        (self.resolve)(
            self.owner,
            POINT {
                x: point.x,
                y: point.y,
            },
        )
    }
    unsafe fn over(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        if effect.is_null() {
            return Err(Error::from_hresult(E_POINTER));
        }
        let path = self.destination(point);
        // Shell handlers may run modal loops. Never hold a RefCell or App borrow
        // while calling one, so synchronous messages can safely enter the host.
        let previous = self.active.borrow_mut().take();
        if let Some(mut active) = previous {
            if path.as_ref() == Some(&active.path) {
                let result = active.target.DragOver(keys, *point, effect);
                active.keys = keys;
                *self.active.borrow_mut() = Some(active);
                return result;
            }
            let _ = active.target.DragLeave();
        }
        let data = self.data.borrow().clone();
        let Some((path, data)) = path.zip(data) else {
            *effect = DROPEFFECT_NONE;
            return Ok(());
        };
        let name: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None)?;
        let target: IDropTarget = item.BindToHandler(None, &BHID_SFUIObject)?;
        target.DragEnter(&data, keys, *point, effect)?;
        *self.active.borrow_mut() = Some(Active { path, target, keys });
        Ok(())
    }
    unsafe fn leave(&self) {
        let active = self.active.borrow_mut().take();
        self.data.borrow_mut().take();
        if let Some(active) = active {
            let _ = active.target.DragLeave();
        }
        if let Some(helper) = &self.helper {
            let _ = helper.DragLeave();
        }
    }
}
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<'_, IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        unsafe {
            if effect.is_null() {
                return Err(Error::from_hresult(E_POINTER));
            }
            self.leave();
            *self.data.borrow_mut() = Some(data.ok()?.clone());
            if let Err(error) = self.over(keys, point, effect) {
                *effect = DROPEFFECT_NONE;
                crate::diagnostics::trace(format!("Files: drag enter failed: {error}"));
            }
            if let Some(helper) = &self.helper {
                let position = POINT {
                    x: point.x,
                    y: point.y,
                };
                let _ = helper.DragEnter(self.owner, data.ok()?, &position, *effect);
            }
            Ok(())
        }
    }
    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        unsafe {
            if effect.is_null() {
                return Err(Error::from_hresult(E_POINTER));
            }
            if let Err(error) = self.over(keys, point, effect) {
                *effect = DROPEFFECT_NONE;
                crate::diagnostics::trace(format!("Files: drag over failed: {error}"));
            }
            if let Some(helper) = &self.helper {
                let position = POINT {
                    x: point.x,
                    y: point.y,
                };
                let _ = helper.DragOver(&position, *effect);
            }
            Ok(())
        }
    }
    fn DragLeave(&self) -> Result<()> {
        unsafe {
            self.leave();
        }
        Ok(())
    }
    fn Drop(
        &self,
        data: Ref<'_, IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        unsafe {
            if effect.is_null() {
                return Err(Error::from_hresult(E_POINTER));
            }
            let destination = self.destination(point);
            let (same_folder, buttons) =
                self.active
                    .borrow()
                    .as_ref()
                    .map_or((false, MODIFIERKEYS_FLAGS(0)), |active| {
                        (
                            destination.as_ref() == Some(&active.path),
                            active.keys & (MK_LBUTTON | MK_RBUTTON),
                        )
                    });
            // Drop arrives after releasing the button. A synthetic DragOver at
            // this point erases the Shell handler's right-drag state and skips
            // its Copy/Move/Link menu. Revalidate the destination without
            // replaying movement for an unchanged folder.
            if !same_folder {
                if let Err(error) = self.over(keys | buttons, point, effect) {
                    *effect = DROPEFFECT_NONE;
                    self.leave();
                    return Err(error);
                }
            }
            let active = self.active.borrow_mut().take();
            self.data.borrow_mut().take();
            let result = if let Some(active) = active {
                let result = active.target.Drop(data.ok()?, keys, *point, effect);
                crate::diagnostics::trace(format!(
                    "Files: drop {:?}, effect={}, success={}",
                    active.path,
                    (*effect).0,
                    result.is_ok()
                ));
                result
            } else {
                *effect = DROPEFFECT_NONE;
                Ok(())
            };
            if let Some(helper) = &self.helper {
                let position = POINT {
                    x: point.x,
                    y: point.y,
                };
                let _ = helper.Drop(data.ok()?, &position, *effect);
            }
            result
        }
    }
}

pub struct Registration {
    owner: HWND,
    _target: IDropTarget,
}
impl Registration {
    pub unsafe fn new(owner: HWND, resolve: Resolve) -> Result<Self> {
        let target: IDropTarget = Target {
            owner,
            resolve,
            data: RefCell::new(None),
            active: RefCell::new(None),
            helper: CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok(),
        }
        .into();
        RegisterDragDrop(owner, &target)?;
        Ok(Self {
            owner,
            _target: target,
        })
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            let _ = RevokeDragDrop(self.owner);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    thread_local! {
        static DESTINATION: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    }
    unsafe fn destination(_: HWND, point: POINT) -> Option<PathBuf> {
        (point.x >= 0)
            .then(|| DESTINATION.with(|path| path.borrow().clone()))
            .flatten()
    }
    fn wait_for(mut condition: impl FnMut() -> bool) {
        for _ in 0..500 {
            unsafe {
                let mut message = MSG::default();
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            if condition() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(condition(), "Windows file transfer did not complete");
    }
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe {
                OleUninitialize();
            }
        }
    }
    struct Window(HWND);
    impl Drop for Window {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
    #[test]
    fn real_shell_transfers_preserve_cross_folder_paths_and_respect_copy_move_cancel() {
        unsafe {
            OleInitialize(None).unwrap();
            let _apartment = Apartment;
            let root = Fixture(std::env::temp_dir().join("opencode").join(format!(
                    "native-drag-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                )));
            let left = root.0.join("left");
            let right = root.0.join("right");
            let copies = root.0.join("copies");
            let moves = root.0.join("moves");
            for path in [&left, &right, &copies, &moves] {
                std::fs::create_dir_all(path).unwrap();
            }
            let paths = [left.join("Первый β.txt"), right.join("Second.txt")];
            std::fs::write(&paths[0], b"first cross-folder bytes").unwrap();
            std::fs::write(&paths[1], b"second cross-folder bytes").unwrap();
            let data = data_object(&paths).unwrap();
            let format = FORMATETC {
                cfFormat: CF_HDROP.0,
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
                ..Default::default()
            };
            let mut storage = data.GetData(&format).unwrap();
            let drop = HDROP(storage.u.hGlobal.0);
            assert_eq!(DragQueryFileW(drop, u32::MAX, None), 2);
            for (index, path) in paths.iter().enumerate() {
                let length = DragQueryFileW(drop, index as u32, None);
                let mut name = vec![0; length as usize + 1];
                assert_eq!(DragQueryFileW(drop, index as u32, Some(&mut name)), length);
                assert_eq!(
                    PathBuf::from(String::from_utf16(&name[..length as usize]).unwrap()),
                    *path
                );
            }
            ReleaseStgMedium(&mut storage);
            let window = Window(
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    w!("STATIC"),
                    w!("Owned file transfer test"),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap(),
            );
            let target: IDropTarget = Target {
                owner: window.0,
                resolve: destination,
                data: RefCell::new(None),
                active: RefCell::new(None),
                helper: None,
            }
            .into();
            let point = POINTL { x: 0, y: 0 };
            DESTINATION.with(|path| *path.borrow_mut() = Some(copies.clone()));
            let mut effect = DROPEFFECT_COPY | DROPEFFECT_MOVE;
            target
                .DragEnter(&data, MK_LBUTTON | MK_CONTROL, point, &mut effect)
                .unwrap();
            assert!(
                effect.contains(DROPEFFECT_COPY),
                "copy target rejected the file object: {}",
                effect.0
            );
            target.DragLeave().unwrap();
            assert!(!copies.join(paths[0].file_name().unwrap()).exists());
            effect = DROPEFFECT_COPY | DROPEFFECT_MOVE;
            target
                .DragEnter(&data, MK_LBUTTON | MK_CONTROL, point, &mut effect)
                .unwrap();
            target.Drop(&data, MK_CONTROL, point, &mut effect).unwrap();
            wait_for(|| {
                paths
                    .iter()
                    .all(|path| copies.join(path.file_name().unwrap()).exists())
            });
            for path in &paths {
                assert_eq!(
                    std::fs::read(path).unwrap(),
                    std::fs::read(copies.join(path.file_name().unwrap())).unwrap()
                );
            }
            DESTINATION.with(|path| *path.borrow_mut() = Some(moves.clone()));
            effect = DROPEFFECT_COPY | DROPEFFECT_MOVE;
            target
                .DragEnter(&data, MK_LBUTTON | MK_SHIFT, point, &mut effect)
                .unwrap();
            assert!(effect.contains(DROPEFFECT_MOVE));
            target.Drop(&data, MK_SHIFT, point, &mut effect).unwrap();
            wait_for(|| {
                paths
                    .iter()
                    .all(|path| !path.exists() && moves.join(path.file_name().unwrap()).exists())
            });
            assert_eq!(
                std::fs::read(moves.join(paths[0].file_name().unwrap())).unwrap(),
                b"first cross-folder bytes"
            );
            assert_eq!(
                std::fs::read(moves.join(paths[1].file_name().unwrap())).unwrap(),
                b"second cross-folder bytes"
            );
            let moved = paths.map(|path| moves.join(path.file_name().unwrap()));
            let data = data_object(&moved).unwrap();
            effect = DROPEFFECT_COPY | DROPEFFECT_MOVE;
            target
                .DragEnter(&data, MK_LBUTTON, POINTL { x: -1, y: 0 }, &mut effect)
                .unwrap();
            assert_eq!(effect, DROPEFFECT_NONE);
            target
                .Drop(
                    &data,
                    MODIFIERKEYS_FLAGS(0),
                    POINTL { x: -1, y: 0 },
                    &mut effect,
                )
                .unwrap();
            assert!(moved.iter().all(|path| path.exists()));
            DESTINATION.with(|path| *path.borrow_mut() = None);
        }
    }
    #[test]
    fn source_requires_button_release_and_escape_cancels() {
        for button in [MK_LBUTTON, MK_RBUTTON] {
            let source: IDropSource = Source { button }.into();
            unsafe {
                assert_eq!(source.QueryContinueDrag(false, button), S_OK);
                assert_eq!(
                    source.QueryContinueDrag(false, MK_LBUTTON | MK_RBUTTON),
                    S_OK
                );
                assert_eq!(
                    source.QueryContinueDrag(false, MODIFIERKEYS_FLAGS(0)),
                    DRAGDROP_S_DROP
                );
                let other = if button == MK_LBUTTON {
                    MK_RBUTTON
                } else {
                    MK_LBUTTON
                };
                assert_eq!(source.QueryContinueDrag(false, other), DRAGDROP_S_DROP);
                assert_eq!(source.QueryContinueDrag(true, button), DRAGDROP_S_CANCEL);
            }
        }
    }
}
