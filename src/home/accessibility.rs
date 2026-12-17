//! UIA for the currently painted filesystem/Home/Gallery viewport. This is not a
//! provider for the hidden Shell view, offscreen items, or custom popup menus.
//!
//! Integration: declare `pub(crate) mod accessibility;` in home.rs; call
//! `get_object` for WM_GETOBJECT outside `crate::with`; call `refresh` after
//! painting (again outside the App borrow), and `retire` on tab/navigation
//! changes and before closing the frame. See the integration report.
#![allow(non_snake_case, non_upper_case_globals)] // SDK COM names and constants
use super::*;
use std::{
    collections::HashMap,
    ffi::c_void,
    ptr,
    sync::{
        atomic::{AtomicBool, AtomicI32, Ordering},
        Arc, Mutex,
    },
    thread::{self, ThreadId},
};
use windows::Win32::{
    System::{
        Com::SAFEARRAY,
        Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement},
        Variant::{VARIANT, VT_I4, VT_UNKNOWN},
    },
    UI::Accessibility::*,
};
use windows_core::{IUnknown, IUnknown_Vtbl, Interface};

// These three ABI declarations deliberately use raw output pointers. The
// windows 0.61 generated implementation traits return Result<Interface>, which
// cannot express UIA's required S_OK + null for absent relatives/patterns. Never
// manufacture a null Rust Interface or return an error for an absent pattern.
#[windows_core::interface("d6dd68d1-86fd-4332-8666-9abedea2d24c")]
unsafe trait Simple: IUnknown {
    fn ProviderOptions(&self, out: *mut ProviderOptions) -> HRESULT;
    fn GetPatternProvider(&self, id: UIA_PATTERN_ID, out: *mut *mut c_void) -> HRESULT;
    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID, out: *mut VARIANT) -> HRESULT;
    fn HostRawElementProvider(&self, out: *mut *mut c_void) -> HRESULT;
}

#[windows_core::interface("f7063da8-8359-439c-9297-bbc5299a7d87")]
unsafe trait Fragment: IUnknown {
    fn Navigate(&self, direction: NavigateDirection, out: *mut *mut c_void) -> HRESULT;
    fn GetRuntimeId(&self, out: *mut *mut SAFEARRAY) -> HRESULT;
    fn BoundingRectangle(&self, out: *mut UiaRect) -> HRESULT;
    fn GetEmbeddedFragmentRoots(&self, out: *mut *mut SAFEARRAY) -> HRESULT;
    fn SetFocus(&self) -> HRESULT;
    fn FragmentRoot(&self, out: *mut *mut c_void) -> HRESULT;
}

#[windows_core::interface("620ce2a5-ab8f-40a9-86cb-de3c75599b58")]
unsafe trait Root: IUnknown {
    fn ElementProviderFromPoint(&self, x: f64, y: f64, out: *mut *mut c_void) -> HRESULT;
    fn GetFocus(&self, out: *mut *mut c_void) -> HRESULT;
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Home,
    Folders,
    Files,
    Sections,
    Item(String),
    Checkbox(String),
    Column(usize),
    Section(usize),
    Expander(bool), // true = folders
}

#[derive(Clone)]
struct Element {
    key: Key,
    parent: Key,
    id: i32,
    name: String,
    description: String,
    rect: RECT, // clipped, physical screen coordinates
    selected: bool,
    expanded: bool,
    focusable: bool,
}

#[derive(Clone)]
struct Snapshot {
    elements: Vec<Element>,
    focus: Option<Key>,
}

struct Context {
    hwnd: usize,
    view: usize,
    owner: ThreadId,
    generation: i32,
    retired: AtomicBool,
    snapshot: Mutex<Snapshot>,
}

thread_local! {
    static CURRENT: RefCell<Option<Arc<Context>>> = const { RefCell::new(None) };
}
static GENERATION: AtomicI32 = AtomicI32::new(1);
static ELEMENT_ID: AtomicI32 = AtomicI32::new(1);

fn unavailable() -> Error {
    Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}
fn unsupported() -> Error {
    Error::from_hresult(HRESULT(UIA_E_NOTSUPPORTED as i32))
}
fn rejected() -> Error {
    Error::from_hresult(HRESULT(0x80010001u32 as i32)) // RPC_E_CALL_REJECTED
}

impl Context {
    fn check(&self) -> Result<()> {
        if thread::current().id() != self.owner {
            return Err(Error::from_hresult(HRESULT(0x8001010eu32 as i32)));
        }
        if self.retired.load(Ordering::Acquire) {
            return Err(unavailable());
        }
        let hwnd = HWND(self.hwnd as _);
        if unsafe { !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() } {
            return Err(unavailable());
        }
        // Do not let a cached provider operate on another tab, even before the
        // application's retire/refresh hook has run. Reentrant borrows fail.
        crate::with(|a| {
            a.h.0 as usize == self.hwnd
                && a.tab().custom_view()
                && a.tab().view.identity() == self.view
        })
        .ok_or_else(rejected)?
        .then_some(())
        .ok_or_else(unavailable)
    }

    fn snapshot(&self) -> Result<Snapshot> {
        self.check()?;
        self.snapshot
            .lock()
            .map(|s| s.clone())
            .map_err(|_| unavailable())
    }

    fn node(self: &Arc<Self>, element: &Element) -> IRawElementProviderSimple {
        let raw: Simple = Node {
            context: self.clone(),
            key: element.key.clone(),
            id: element.id,
        }
        .into();
        // The custom declaration above has exactly the SDK IID and ABI.
        raw.cast()
            .expect("Simple and IRawElementProviderSimple share an IID")
    }
}

// No automatic IAgileObject/free-threaded marshaler: all access is on the
// creating OLE STA via standard COM marshaling. Also reject direct wrong-thread
// calls rather than reading another thread's APP thread-local storage.
#[windows_core::implement(
    Simple,
    Fragment,
    Root,
    IInvokeProvider,
    ISelectionItemProvider,
    ISelectionProvider,
    IExpandCollapseProvider,
    IScrollProvider,
    IToggleProvider,
    Agile = false
)]
struct Node {
    context: Arc<Context>,
    key: Key,
    id: i32,
}

impl Node_Impl {
    fn element(&self) -> Result<(Snapshot, Element)> {
        let snapshot = self.context.snapshot()?;
        let element = snapshot
            .elements
            .iter()
            .find(|e| e.key == self.key && e.id == self.id)
            .cloned()
            .ok_or_else(unavailable)?;
        Ok((snapshot, element))
    }

    fn provider(&self, snapshot: &Snapshot, key: &Key) -> Result<IRawElementProviderSimple> {
        snapshot
            .elements
            .iter()
            .find(|e| &e.key == key)
            .map(|e| self.context.node(e))
            .ok_or_else(unavailable)
    }

    fn action(&self, action: Action) -> Result<()> {
        self.element()?;
        let key = self.key.clone();
        let result = crate::with(|a| unsafe {
            if a.on_files() {
                if let Key::Checkbox(path) = &key {
                    if a.files_pointer_active() {
                        return Err(rejected());
                    }
                    let files = a.tab().files.as_ref().ok_or_else(unavailable)?;
                    if !files.page.checkboxes() {
                        return Err(unavailable());
                    }
                    let index = files
                        .model
                        .entries
                        .iter()
                        .position(|e| e.path.to_string_lossy() == path.as_str())
                        .ok_or_else(unavailable)?;
                    match action {
                        Action::Toggle => a.files_select(Some(index), true, false),
                        Action::Focus => {
                            let files = a.tabs[a.index].files.as_mut().unwrap();
                            files.page.cursor = Some(index);
                            files.page.ensure_visible(index);
                            a.focus_area = FocusArea::Files;
                            SetFocus(Some(a.h));
                            a.redraw();
                        }
                        _ => return Err(unsupported()),
                    }
                    return Ok(());
                }
                if let Key::Column(index) = &key {
                    if action == Action::Invoke {
                        a.files_action(&format!(
                            "file:sort:{}",
                            crate::files::detail_header_id(*index)
                        ));
                    } else if action == Action::Focus {
                        a.tabs[a.index].files.as_mut().unwrap().header = *index;
                        a.focus_area = FocusArea::Header;
                        SetFocus(Some(a.h));
                        a.redraw();
                    } else {
                        return Err(unsupported());
                    }
                    return Ok(());
                }
                if let Key::Item(path) = &key {
                    let files = a.tab().files.as_ref().ok_or_else(unavailable)?;
                    let index = files
                        .model
                        .entries
                        .iter()
                        .position(|e| e.path.to_string_lossy() == path.as_str())
                        .ok_or_else(unavailable)?;
                    let selected = files.page.selected.contains(&index);
                    match action {
                        Action::Select => a.files_select(Some(index), false, false),
                        Action::Add if !selected => a.files_select(Some(index), true, false),
                        Action::Remove if selected => a.files_select(Some(index), true, false),
                        Action::Focus => {
                            let files = a.tabs[a.index].files.as_mut().unwrap();
                            files.page.cursor = Some(index);
                            files.page.ensure_visible(index);
                            a.focus_area = FocusArea::Files;
                            SetFocus(Some(a.h));
                            a.redraw();
                        }
                        Action::Invoke => a.files_open(index, false),
                        Action::Add | Action::Remove => {}
                        _ => return Err(unsupported()),
                    }
                    return Ok(());
                }
            }
            if a.on_gallery() {
                if let Key::Item(path) = &key {
                    let index = a
                        .gallery_library
                        .entries
                        .iter()
                        .position(|e| e.path == *path)
                        .ok_or_else(unavailable)?;
                    let selected = a.tab().gallery.selected.contains(&index);
                    match action {
                        Action::Select => a.gallery_select(Some(index), false, false),
                        Action::Add if !selected => a.gallery_select(Some(index), true, false),
                        Action::Remove if selected => a.gallery_select(Some(index), true, false),
                        Action::Focus => {
                            a.tabs[a.index].gallery.cursor = Some(index);
                            a.focus_area = FocusArea::Files;
                            SetFocus(Some(a.h));
                            a.redraw();
                        }
                        Action::Invoke => a.gallery_open(&format!("gallery:item:{index}")),
                        Action::Add | Action::Remove => {}
                        _ => return Err(unsupported()),
                    }
                    return Ok(());
                }
            }
            match (&key, action) {
                (Key::Item(path), Action::Focus) => {
                    let page = &mut a.tabs[a.index].home;
                    page.cursor = Some(path.clone());
                    page.section_focus = None;
                    page.keyboard = true;
                    a.focus_area = FocusArea::Files;
                    SetFocus(Some(a.h));
                    a.redraw();
                    Ok(())
                }
                (Key::Item(path), Action::Select | Action::Add | Action::Remove) => {
                    let index = a
                        .library
                        .entries
                        .iter()
                        .position(|e| e.path == *path)
                        .ok_or_else(unavailable)?;
                    a.tabs[a.index].sync_selection();
                    let selected = a
                        .tab()
                        .home
                        .selected
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(path));
                    if (action == Action::Add && selected)
                        || (action == Action::Remove && !selected)
                    {
                        a.redraw();
                        return Ok(());
                    }
                    if a.home_select(Some(index), action != Action::Select, false) {
                        Ok(())
                    } else {
                        Err(unsupported())
                    }
                }
                (Key::Item(path), Action::Invoke) => {
                    let entry = a
                        .library
                        .entries
                        .iter()
                        .find(|e| e.path == *path)
                        .ok_or_else(unavailable)?;
                    if entry.folder {
                        let target = entry.path.clone();
                        // Unlike App::go, this boundary must preserve navigation
                        // errors for the caller rather than merely show a dialog.
                        a.go(target, 0);
                        Ok(())
                    } else {
                        let result = ShellExecuteW(
                            Some(a.h),
                            w!("open"),
                            &HSTRING::from(path),
                            None,
                            None,
                            SW_SHOWNORMAL,
                        );
                        if result.0 as isize > 32 {
                            Ok(())
                        } else {
                            Err(Error::from_hresult(E_FAIL))
                        }
                    }
                }
                (Key::Section(i), Action::Invoke | Action::Select | Action::Add) => {
                    if action == Action::Invoke || a.tab().home.section != *i {
                        a.home_action(&format!("home:section:{i}"));
                    }
                    Ok(())
                }
                (Key::Section(i), Action::Remove) if a.tab().home.section != *i => Ok(()),
                (Key::Section(i), Action::Focus) => {
                    a.tabs[a.index].home.section_focus = Some(SectionFocus::Tab(*i));
                    a.tabs[a.index].home.keyboard = true;
                    a.focus_area = FocusArea::Files;
                    SetFocus(Some(a.h));
                    a.redraw();
                    Ok(())
                }
                (Key::Expander(folders), Action::Invoke | Action::Expand | Action::Collapse) => {
                    let page = &a.tab().home;
                    let closed = if *folders {
                        page.hide_folders
                    } else {
                        page.hide_files
                    };
                    if action == Action::Invoke
                        || (action == Action::Expand && closed)
                        || (action == Action::Collapse && !closed)
                    {
                        a.home_action(if *folders {
                            "home:folders"
                        } else {
                            "home:files"
                        });
                    }
                    Ok(())
                }
                (Key::Expander(false), Action::Focus) => {
                    a.tabs[a.index].home.section_focus = Some(SectionFocus::Toggle);
                    a.tabs[a.index].home.keyboard = true;
                    a.focus_area = FocusArea::Files;
                    SetFocus(Some(a.h));
                    a.redraw();
                    Ok(())
                }
                (Key::Home, Action::Focus) => {
                    a.focus_area = FocusArea::Files;
                    SetFocus(Some(a.h));
                    a.redraw();
                    Ok(())
                }
                _ => Err(unsupported()),
            }
        })
        .ok_or_else(rejected)?;
        // Paint publishes new rectangles/state. Do not raise events while App
        // is borrowed, or report a change from a pre-paint layout snapshot.
        result
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Focus,
    Invoke,
    Select,
    Add,
    Remove,
    Expand,
    Collapse,
    Toggle,
}

unsafe fn output<T>(out: *mut T, value: T) -> Result<()> {
    if out.is_null() {
        return Err(Error::from_hresult(E_POINTER));
    }
    out.write(value);
    Ok(())
}

unsafe fn interface_output<T: Interface>(out: *mut *mut c_void, value: Option<T>) -> Result<()> {
    output(out, value.map_or(ptr::null_mut(), Interface::into_raw))
}

impl Simple_Impl for Node_Impl {
    unsafe fn ProviderOptions(&self, out: *mut ProviderOptions) -> HRESULT {
        (|| {
            self.element()?;
            output(
                out,
                ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading,
            )
        })()
        .into()
    }
    unsafe fn GetPatternProvider(&self, id: UIA_PATTERN_ID, out: *mut *mut c_void) -> HRESULT {
        (|| {
            output(out, ptr::null_mut())?;
            let provider = self.context.node(&self.element()?.1);
            let pattern: Option<IUnknown> = match (&self.key, id) {
                (Key::Checkbox(_), UIA_TogglePatternId) => {
                    Some(provider.cast::<IToggleProvider>()?.cast()?)
                }
                (
                    Key::Item(_) | Key::Column(_) | Key::Section(_) | Key::Expander(_),
                    UIA_InvokePatternId,
                ) => Some(provider.cast::<IInvokeProvider>()?.cast()?),
                (Key::Item(_) | Key::Section(_), UIA_SelectionItemPatternId) => {
                    Some(provider.cast::<ISelectionItemProvider>()?.cast()?)
                }
                (Key::Folders | Key::Files | Key::Sections, UIA_SelectionPatternId) => {
                    Some(provider.cast::<ISelectionProvider>()?.cast()?)
                }
                (Key::Expander(_), UIA_ExpandCollapsePatternId) => {
                    Some(provider.cast::<IExpandCollapseProvider>()?.cast()?)
                }
                (Key::Files, UIA_ScrollPatternId)
                    if crate::with(|a| a.on_files()).unwrap_or(false) =>
                {
                    Some(provider.cast::<IScrollProvider>()?.cast()?)
                }
                _ => None,
            };
            interface_output(out, pattern)
        })()
        .into()
    }
    unsafe fn GetPropertyValue(&self, id: UIA_PROPERTY_ID, out: *mut VARIANT) -> HRESULT {
        (|| {
            output(out, VARIANT::default())?;
            let (snapshot, e) = self.element()?;
            let control = match e.key {
                Key::Home => UIA_PaneControlTypeId,
                Key::Folders | Key::Files => UIA_ListControlTypeId,
                Key::Sections => UIA_TabControlTypeId,
                Key::Item(_) => UIA_ListItemControlTypeId,
                Key::Checkbox(_) => UIA_CheckBoxControlTypeId,
                Key::Column(_) => UIA_HeaderItemControlTypeId,
                Key::Section(_) => UIA_TabItemControlTypeId,
                _ => UIA_ButtonControlTypeId,
            };
            let value = match id {
                UIA_NamePropertyId => VARIANT::from(e.name.as_str()),
                UIA_HelpTextPropertyId => VARIANT::from(e.description.as_str()),
                UIA_ControlTypePropertyId => VARIANT::from(control.0),
                UIA_FrameworkIdPropertyId => VARIANT::from("RustExplorer"),
                UIA_AutomationIdPropertyId => {
                    VARIANT::from(format!("home-{}-{}", self.context.generation, e.id).as_str())
                }
                UIA_IsEnabledPropertyId
                | UIA_IsControlElementPropertyId
                | UIA_IsContentElementPropertyId => VARIANT::from(true),
                UIA_IsKeyboardFocusablePropertyId => VARIANT::from(e.focusable),
                UIA_IsTogglePatternAvailablePropertyId => {
                    VARIANT::from(matches!(self.key, Key::Checkbox(_)))
                }
                UIA_ToggleToggleStatePropertyId if matches!(self.key, Key::Checkbox(_)) => {
                    VARIANT::from(if e.selected {
                        ToggleState_On.0
                    } else {
                        ToggleState_Off.0
                    })
                }
                UIA_IsInvokePatternAvailablePropertyId => VARIANT::from(matches!(
                    self.key,
                    Key::Item(_) | Key::Column(_) | Key::Section(_) | Key::Expander(_)
                )),
                UIA_IsSelectionItemPatternAvailablePropertyId => {
                    VARIANT::from(matches!(self.key, Key::Item(_) | Key::Section(_)))
                }
                UIA_IsSelectionPatternAvailablePropertyId => VARIANT::from(matches!(
                    self.key,
                    Key::Folders | Key::Files | Key::Sections
                )),
                UIA_IsExpandCollapsePatternAvailablePropertyId => {
                    VARIANT::from(matches!(self.key, Key::Expander(_)))
                }
                UIA_IsScrollPatternAvailablePropertyId => VARIANT::from(
                    self.key == Key::Files && crate::with(|a| a.on_files()).unwrap_or(false),
                ),
                UIA_HasKeyboardFocusPropertyId => {
                    VARIANT::from(snapshot.focus.as_ref() == Some(&self.key))
                }
                UIA_IsOffscreenPropertyId => VARIANT::from(false),
                _ => VARIANT::default(),
            };
            // Replace the initialized VARIANT, rather than leaking any value.
            *out = value;
            Ok(())
        })()
        .into()
    }
    unsafe fn HostRawElementProvider(&self, out: *mut *mut c_void) -> HRESULT {
        (|| {
            output(out, ptr::null_mut())?;
            self.element()?;
            interface_output(
                out,
                if self.key == Key::Home {
                    Some(UiaHostProviderFromHwnd(HWND(self.context.hwnd as _))?)
                } else {
                    None
                },
            )
        })()
        .into()
    }
}

impl Fragment_Impl for Node_Impl {
    unsafe fn Navigate(&self, direction: NavigateDirection, out: *mut *mut c_void) -> HRESULT {
        (|| {
            output(out, ptr::null_mut())?;
            let (s, e) = self.element()?;
            let siblings: Vec<_> = s
                .elements
                .iter()
                .filter(|n| n.key != Key::Home && n.parent == e.parent)
                .collect();
            let pos = siblings.iter().position(|n| n.key == self.key);
            let target = match direction {
                NavigateDirection_Parent if self.key != Key::Home => {
                    s.elements.iter().find(|n| n.key == e.parent)
                }
                NavigateDirection_FirstChild => s
                    .elements
                    .iter()
                    .find(|n| n.key != Key::Home && n.parent == self.key),
                NavigateDirection_LastChild => s
                    .elements
                    .iter()
                    .rev()
                    .find(|n| n.key != Key::Home && n.parent == self.key),
                NavigateDirection_NextSibling if self.key != Key::Home => {
                    pos.and_then(|i| siblings.get(i + 1).copied())
                }
                NavigateDirection_PreviousSibling if self.key != Key::Home => pos
                    .and_then(|i| i.checked_sub(1))
                    .and_then(|i| siblings.get(i).copied()),
                NavigateDirection_Parent
                | NavigateDirection_NextSibling
                | NavigateDirection_PreviousSibling => None,
                _ => return Err(Error::from_hresult(E_INVALIDARG)),
            };
            interface_output(
                out,
                target
                    .map(|n| self.context.node(n).cast::<IRawElementProviderFragment>())
                    .transpose()?,
            )
        })()
        .into()
    }
    unsafe fn GetRuntimeId(&self, out: *mut *mut SAFEARRAY) -> HRESULT {
        (|| {
            output(out, ptr::null_mut())?;
            self.element()?;
            // The HWND host supplies the root runtime ID.
            if self.key == Key::Home {
                return Ok(());
            }
            let values = [UiaAppendRuntimeId as i32, self.context.generation, self.id];
            output(out, int_array(&values)?)
        })()
        .into()
    }
    unsafe fn BoundingRectangle(&self, out: *mut UiaRect) -> HRESULT {
        (|| {
            output(out, UiaRect::default())?;
            let r = self.element()?.1.rect;
            output(
                out,
                UiaRect {
                    left: r.left as f64,
                    top: r.top as f64,
                    width: (r.right - r.left) as f64,
                    height: (r.bottom - r.top) as f64,
                },
            )
        })()
        .into()
    }
    unsafe fn GetEmbeddedFragmentRoots(&self, out: *mut *mut SAFEARRAY) -> HRESULT {
        (|| {
            output(out, ptr::null_mut())?;
            self.element()?;
            Ok(())
        })()
        .into()
    }
    unsafe fn SetFocus(&self) -> HRESULT {
        self.action(Action::Focus).into()
    }
    unsafe fn FragmentRoot(&self, out: *mut *mut c_void) -> HRESULT {
        (|| {
            output(out, ptr::null_mut())?;
            let (s, _) = self.element()?;
            interface_output(
                out,
                Some(
                    self.provider(&s, &Key::Home)?
                        .cast::<IRawElementProviderFragmentRoot>()?,
                ),
            )
        })()
        .into()
    }
}

impl Root_Impl for Node_Impl {
    unsafe fn ElementProviderFromPoint(&self, x: f64, y: f64, out: *mut *mut c_void) -> HRESULT {
        (|| {
            output(out, ptr::null_mut())?;
            let (s, _) = self.element()?;
            if self.key != Key::Home {
                return Err(unsupported());
            }
            let target = s.elements.iter().rev().find(|e| {
                x >= e.rect.left as f64
                    && x < e.rect.right as f64
                    && y >= e.rect.top as f64
                    && y < e.rect.bottom as f64
            });
            interface_output(
                out,
                target
                    .map(|e| self.context.node(e).cast::<IRawElementProviderFragment>())
                    .transpose()?,
            )
        })()
        .into()
    }
    unsafe fn GetFocus(&self, out: *mut *mut c_void) -> HRESULT {
        (|| {
            output(out, ptr::null_mut())?;
            let (s, _) = self.element()?;
            if self.key != Key::Home {
                return Err(unsupported());
            }
            interface_output(
                out,
                s.focus
                    .as_ref()
                    .map(|key| {
                        self.provider(&s, key)?
                            .cast::<IRawElementProviderFragment>()
                    })
                    .transpose()?,
            )
        })()
        .into()
    }
}

impl IInvokeProvider_Impl for Node_Impl {
    fn Invoke(&self) -> Result<()> {
        self.action(Action::Invoke)
    }
}
impl IToggleProvider_Impl for Node_Impl {
    fn Toggle(&self) -> Result<()> {
        self.action(Action::Toggle)
    }
    fn ToggleState(&self) -> Result<ToggleState> {
        let e = self.element()?.1;
        if !matches!(e.key, Key::Checkbox(_)) {
            return Err(unsupported());
        }
        Ok(if e.selected {
            ToggleState_On
        } else {
            ToggleState_Off
        })
    }
}
impl ISelectionItemProvider_Impl for Node_Impl {
    fn Select(&self) -> Result<()> {
        self.action(Action::Select)
    }
    fn AddToSelection(&self) -> Result<()> {
        self.action(Action::Add)
    }
    fn RemoveFromSelection(&self) -> Result<()> {
        self.action(Action::Remove)
    }
    fn IsSelected(&self) -> Result<BOOL> {
        Ok(self.element()?.1.selected.into())
    }
    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        let (s, e) = self.element()?;
        self.provider(&s, &e.parent)
    }
}
impl ISelectionProvider_Impl for Node_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let (s, _) = self.element()?;
        if !matches!(self.key, Key::Folders | Key::Files | Key::Sections) {
            return Err(unsupported());
        }
        let providers: Vec<_> = s
            .elements
            .iter()
            .filter(|e| e.parent == self.key && e.selected)
            .map(|e| self.context.node(e))
            .collect();
        unsafe {
            let array = SafeArrayCreateVector(VT_UNKNOWN, 0, providers.len() as u32);
            if array.is_null() {
                return Err(Error::from_hresult(E_OUTOFMEMORY));
            }
            for (i, provider) in providers.iter().enumerate() {
                if let Err(e) = SafeArrayPutElement(array, &(i as i32), provider.as_raw()) {
                    let _ = SafeArrayDestroy(array);
                    return Err(e);
                }
            }
            Ok(array)
        }
    }
    fn CanSelectMultiple(&self) -> Result<BOOL> {
        self.element()?;
        Ok(matches!(self.key, Key::Folders | Key::Files).into())
    }
    fn IsSelectionRequired(&self) -> Result<BOOL> {
        let (snapshot, _) = self.element()?;
        // This provider covers the viewport: the selected tab may itself be
        // clipped out of that viewport. Do not promise a selection in that case.
        Ok((self.key == Key::Sections
            && snapshot
                .elements
                .iter()
                .any(|e| e.parent == self.key && e.selected))
        .into())
    }
}
impl Node_Impl {
    fn file_scroll(&self) -> Result<(f64, f64, bool)> {
        self.element()?;
        if self.key != Key::Files {
            return Err(unsupported());
        }
        crate::with(|a| {
            a.tab().files.as_ref().map(|f| {
                let (percent, fraction) = f.page.scroll_state();
                (percent, fraction, f.page.horizontal())
            })
        })
        .flatten()
        .ok_or_else(unsupported)
    }
    fn file_scroll_to(&self, percent: f64) -> Result<()> {
        self.file_scroll()?;
        crate::with(|a| unsafe {
            let files = a.tabs[a.index].files.as_mut().ok_or_else(unsupported)?;
            files.page.scroll_to(percent);
            InvalidateRect(Some(a.h), Some(&a.body()), false);
            Ok(())
        })
        .ok_or_else(rejected)?
    }
}
impl IScrollProvider_Impl for Node_Impl {
    fn Scroll(&self, horizontal: ScrollAmount, vertical: ScrollAmount) -> Result<()> {
        let (percent, fraction, is_horizontal) = self.file_scroll()?;
        let (amount, inactive) = if is_horizontal {
            (horizontal, vertical)
        } else {
            (vertical, horizontal)
        };
        if inactive != ScrollAmount_NoAmount {
            return Err(unsupported());
        }
        let pages = match amount {
            ScrollAmount_NoAmount => 0.0,
            ScrollAmount_LargeDecrement => -0.9,
            ScrollAmount_LargeIncrement => 0.9,
            ScrollAmount_SmallDecrement => -0.1,
            ScrollAmount_SmallIncrement => 0.1,
            _ => return Err(Error::from_hresult(E_INVALIDARG)),
        };
        if fraction >= 1.0 && pages != 0.0 {
            return Err(unsupported());
        }
        self.file_scroll_to(
            (percent + pages * fraction * 100.0 / (1.0 - fraction).max(0.001)).clamp(0.0, 100.0),
        )
    }
    fn SetScrollPercent(&self, horizontal: f64, vertical: f64) -> Result<()> {
        let (_, _, is_horizontal) = self.file_scroll()?;
        let (percent, inactive) = if is_horizontal {
            (horizontal, vertical)
        } else {
            (vertical, horizontal)
        };
        if inactive != -1.0
            || !percent.is_finite()
            || (percent != -1.0 && !(0.0..=100.0).contains(&percent))
        {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        if percent == -1.0 {
            Ok(())
        } else {
            self.file_scroll_to(percent)
        }
    }
    fn HorizontalScrollPercent(&self) -> Result<f64> {
        let (p, f, horizontal) = self.file_scroll()?;
        Ok(if !horizontal || f >= 1.0 { -1.0 } else { p })
    }
    fn VerticalScrollPercent(&self) -> Result<f64> {
        let (p, f, horizontal) = self.file_scroll()?;
        Ok(if horizontal || f >= 1.0 { -1.0 } else { p })
    }
    fn HorizontalViewSize(&self) -> Result<f64> {
        let (_, f, horizontal) = self.file_scroll()?;
        Ok(if horizontal {
            f.clamp(0.0, 1.0) * 100.0
        } else {
            100.0
        })
    }
    fn VerticalViewSize(&self) -> Result<f64> {
        let (_, f, horizontal) = self.file_scroll()?;
        Ok(if horizontal {
            100.0
        } else {
            f.clamp(0.0, 1.0) * 100.0
        })
    }
    fn HorizontallyScrollable(&self) -> Result<BOOL> {
        let (_, f, horizontal) = self.file_scroll()?;
        Ok((horizontal && f < 1.0).into())
    }
    fn VerticallyScrollable(&self) -> Result<BOOL> {
        let (_, f, horizontal) = self.file_scroll()?;
        Ok((!horizontal && f < 1.0).into())
    }
}

impl IExpandCollapseProvider_Impl for Node_Impl {
    fn Expand(&self) -> Result<()> {
        self.action(Action::Expand)
    }
    fn Collapse(&self) -> Result<()> {
        self.action(Action::Collapse)
    }
    fn ExpandCollapseState(&self) -> Result<ExpandCollapseState> {
        let e = self.element()?.1;
        if !matches!(e.key, Key::Expander(_)) {
            return Err(unsupported());
        }
        Ok(if e.expanded {
            ExpandCollapseState_Expanded
        } else {
            ExpandCollapseState_Collapsed
        })
    }
}

unsafe fn int_array(values: &[i32]) -> Result<*mut SAFEARRAY> {
    let array = SafeArrayCreateVector(VT_I4, 0, values.len() as u32);
    if array.is_null() {
        return Err(Error::from_hresult(E_OUTOFMEMORY));
    }
    for (i, value) in values.iter().enumerate() {
        if let Err(e) = SafeArrayPutElement(array, &(i as i32), (value as *const i32).cast()) {
            let _ = SafeArrayDestroy(array);
            return Err(e);
        }
    }
    Ok(array)
}

/// Retire cached COM objects before changing tab/view identity or closing.
pub(crate) fn retire() {
    CURRENT.with(|current| {
        if let Some(context) = current.borrow_mut().take() {
            context.retired.store(true, Ordering::Release);
        }
    });
}

/// Publish only after Home painting has completed and the App borrow is free.
/// Returns false when Home has no trustworthy painted viewport yet.
pub(crate) unsafe fn refresh(hwnd: HWND) -> bool {
    // Painting alone must not allocate a COM tree or invoke UIA. The first
    // WM_GETOBJECT opts in, keeping the normal no-AT rendering path cheap.
    if !CURRENT.with(|current| current.borrow().is_some()) {
        return false;
    }
    publish(hwnd)
}

unsafe fn publish(hwnd: HWND) -> bool {
    let Some(captured) = crate::with(|a| capture(a, hwnd)) else {
        // A reentrant query is temporary; it must not retire an otherwise live
        // provider or wait for the outstanding App borrow to be released.
        return false;
    };
    let Some((view, mut snapshot)) = captured else {
        retire();
        return false;
    };
    let context = CURRENT.with(|current| {
        let mut current = current.borrow_mut();
        if current
            .as_ref()
            .is_some_and(|c| c.view != view || c.hwnd != hwnd.0 as usize)
        {
            if let Some(c) = current.take() {
                c.retired.store(true, Ordering::Release);
            }
        }
        current
            .get_or_insert_with(|| {
                Arc::new(Context {
                    hwnd: hwnd.0 as usize,
                    view,
                    owner: thread::current().id(),
                    generation: GENERATION.fetch_add(1, Ordering::Relaxed),
                    retired: AtomicBool::new(false),
                    snapshot: Mutex::new(Snapshot {
                        elements: vec![],
                        focus: None,
                    }),
                })
            })
            .clone()
    });
    let Ok(mut stored) = context.snapshot.lock() else {
        retire();
        return false;
    };
    let old = stored.clone();
    let ids: HashMap<_, _> = old.elements.iter().map(|e| (e.key.clone(), e.id)).collect();
    for e in &mut snapshot.elements {
        e.id = ids
            .get(&e.key)
            .copied()
            .unwrap_or_else(|| ELEMENT_ID.fetch_add(1, Ordering::Relaxed));
    }
    *stored = snapshot.clone();
    drop(stored);
    if !UiaClientsAreListening().as_bool() {
        return true;
    }
    // UIA clients may synchronously reenter here: no App/Mutex borrow is held.
    let root = context.node(&snapshot.elements[0]);
    if old
        .elements
        .iter()
        .map(|e| &e.key)
        .ne(snapshot.elements.iter().map(|e| &e.key))
    {
        let _ = UiaRaiseStructureChangedEvent(
            &root,
            StructureChangeType_ChildrenInvalidated,
            ptr::null_mut(),
            0,
        );
    }
    for e in &snapshot.elements {
        let Some(previous) = old.elements.iter().find(|p| p.key == e.key) else {
            continue;
        };
        if e.selected != previous.selected {
            let provider = context.node(e);
            if matches!(e.key, Key::Checkbox(_)) {
                let _ = UiaRaiseAutomationPropertyChangedEvent(
                    &provider,
                    UIA_ToggleToggleStatePropertyId,
                    &VARIANT::from(if previous.selected {
                        ToggleState_On.0
                    } else {
                        ToggleState_Off.0
                    }),
                    &VARIANT::from(if e.selected {
                        ToggleState_On.0
                    } else {
                        ToggleState_Off.0
                    }),
                );
            } else {
                let _ = UiaRaiseAutomationEvent(
                    &provider,
                    if e.selected && matches!(e.key, Key::Section(_)) {
                        UIA_SelectionItem_ElementSelectedEventId
                    } else if e.selected {
                        UIA_SelectionItem_ElementAddedToSelectionEventId
                    } else {
                        UIA_SelectionItem_ElementRemovedFromSelectionEventId
                    },
                );
            }
        }
        if matches!(e.key, Key::Expander(_)) && e.expanded != previous.expanded {
            let state = |expanded| {
                VARIANT::from(if expanded {
                    ExpandCollapseState_Expanded.0
                } else {
                    ExpandCollapseState_Collapsed.0
                })
            };
            let _ = UiaRaiseAutomationPropertyChangedEvent(
                &context.node(e),
                UIA_ExpandCollapseExpandCollapseStatePropertyId,
                &state(previous.expanded),
                &state(e.expanded),
            );
        }
    }
    if old
        .elements
        .iter()
        .zip(&snapshot.elements)
        .any(|(a, b)| a.rect != b.rect)
    {
        let _ = UiaRaiseAutomationEvent(&root, UIA_LayoutInvalidatedEventId);
    }
    if old.focus != snapshot.focus {
        if let Some(e) = snapshot
            .elements
            .iter()
            .find(|e| Some(&e.key) == snapshot.focus.as_ref())
        {
            let _ = UiaRaiseAutomationEvent(&context.node(e), UIA_AutomationFocusChangedEventId);
        }
    }
    true
}

/// Call from WM_GETOBJECT outside `with`; return None to use DefWindowProc.
/// A fresh WM_GETOBJECT may capture only when layout/hits have been painted.
pub(crate) unsafe fn get_object(hwnd: HWND, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    if l.0 as i32 != UiaRootObjectId {
        return None;
    }
    if !publish(hwnd) {
        return None;
    }
    let context = CURRENT.with(|current| current.borrow().clone())?;
    let snapshot = context.snapshot().ok()?;
    let root = context.node(snapshot.elements.first()?);
    Some(UiaReturnRawElementProvider(hwnd, w, l, &root))
}

unsafe fn capture(a: &App, hwnd: HWND) -> Option<(usize, Snapshot)> {
    if a.h == hwnd && a.on_files() && IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
        return capture_files(a, hwnd);
    }
    if a.h == hwnd && a.on_gallery() && IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool()
    {
        return capture_gallery(a, hwnd);
    }
    if a.h != hwnd || !a.on_home() || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return None;
    }
    let body = a.body();
    if !a
        .hits
        .iter()
        .any(|(r, id)| id == "home:background" && *r == body)
    {
        return None;
    }
    let mut origin = POINT::default();
    if !ClientToScreen(hwnd, &mut origin).as_bool() {
        return None;
    }
    let screen = |mut r: RECT| {
        OffsetRect(&mut r, origin.x, origin.y);
        r
    };
    let page = &a.tab().home;
    let mut elements = vec![Element {
        key: Key::Home,
        parent: Key::Home,
        id: 0,
        name: "Главная".into(),
        description: "Видимая область главной страницы".into(),
        rect: screen(body),
        selected: false,
        expanded: true,
        focusable: true,
    }];
    // Synthetic containers enclose their painted children, not hidden Shell
    // content. Only containers with actual visible children are published.
    let mut leaves = Vec::new();
    for (rect, id) in &a.hits {
        let mut element = Element {
            key: Key::Home,
            parent: Key::Home,
            id: 0,
            name: String::new(),
            description: String::new(),
            rect: screen(*rect),
            selected: false,
            expanded: true,
            focusable: false,
        };
        if let Some(index) = id
            .strip_prefix("home:item:")
            .and_then(|s| s.parse::<usize>().ok())
        {
            let entry = a.library.entries.get(index)?;
            element.key = Key::Item(entry.path.clone());
            element.parent = if entry.folder {
                Key::Folders
            } else {
                Key::Files
            };
            element.name = entry.name.clone();
            element.description = format!("{} {}", entry.location, entry.date).trim().into();
            element.selected = page
                .selected
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&entry.path));
            element.focusable = true;
        } else if let Some(index) = id
            .strip_prefix("home:section:")
            .and_then(|s| s.parse::<usize>().ok())
        {
            element.key = Key::Section(index);
            element.parent = Key::Sections;
            element.name = ["Недавние", "Избранное", "Общий доступ"]
                .get(index)?
                .to_string();
            element.selected = page.section == index;
            element.focusable = true;
        } else if id == "home:folders" || id == "home:files" {
            let folders = id == "home:folders";
            element.key = Key::Expander(folders);
            element.name = if folders {
                "Быстрый доступ"
            } else {
                "Файлы"
            }
            .into();
            element.expanded = !(if folders {
                page.hide_folders
            } else {
                page.hide_files
            });
            element.focusable = !folders;
        } else {
            // Filter and hover-only row action providers require popup/action
            // lifetime integration. Do not expose an inert Invoke pattern.
            continue;
        }
        if !leaves.iter().any(|e: &Element| e.key == element.key) {
            leaves.push(element);
        }
    }
    for (key, name) in [
        (Key::Folders, "Быстрый доступ"),
        (Key::Sections, "Разделы файлов"),
        (Key::Files, "Файлы"),
    ] {
        let children: Vec<_> = leaves.iter().filter(|e| e.parent == key).collect();
        if let Some(first) = children.first() {
            let mut rect = first.rect;
            for child in &children[1..] {
                rect.left = rect.left.min(child.rect.left);
                rect.top = rect.top.min(child.rect.top);
                rect.right = rect.right.max(child.rect.right);
                rect.bottom = rect.bottom.max(child.rect.bottom);
            }
            elements.push(Element {
                key,
                parent: Key::Home,
                id: 0,
                name: name.into(),
                description: String::new(),
                rect,
                selected: false,
                expanded: true,
                focusable: false,
            });
        }
    }
    elements.extend(leaves);
    let active = GetFocus() == hwnd
        && a.editing == 0
        && a.focus_area == FocusArea::Files
        && GetForegroundWindow() == hwnd;
    let desired = if active {
        match page.section_focus {
            Some(SectionFocus::Tab(i)) => Some(Key::Section(i)),
            Some(SectionFocus::Toggle) => Some(Key::Expander(false)),
            None => page.cursor.clone().map(Key::Item).or(Some(Key::Home)),
        }
    } else {
        None
    };
    let focus = desired.filter(|key| elements.iter().any(|e| &e.key == key));
    Some((a.tab().view.identity(), Snapshot { elements, focus }))
}

unsafe fn capture_gallery(a: &App, hwnd: HWND) -> Option<(usize, Snapshot)> {
    let body = a.body();
    if !a
        .hits
        .iter()
        .any(|(r, id)| id == "gallery:background" && *r == body)
    {
        return None;
    }
    let mut origin = POINT::default();
    if !ClientToScreen(hwnd, &mut origin).as_bool() {
        return None;
    }
    let screen = |mut r: RECT| {
        OffsetRect(&mut r, origin.x, origin.y);
        r
    };
    let root = Element {
        key: Key::Home,
        parent: Key::Home,
        id: 0,
        name: "Галерея".into(),
        description: "Видимые изображения системной коллекции".into(),
        rect: screen(body),
        selected: false,
        expanded: true,
        focusable: true,
    };
    let mut elements = vec![
        root.clone(),
        Element {
            key: Key::Files,
            parent: Key::Home,
            name: "Изображения".into(),
            ..root
        },
    ];
    let page = &a.tab().gallery;
    for (r, id) in &a.hits {
        let Some(index) = id
            .strip_prefix("gallery:item:")
            .and_then(|s| s.parse::<usize>().ok())
        else {
            continue;
        };
        let Some(entry) = a.gallery_library.entries.get(index) else {
            continue;
        };
        let mut clipped = RECT::default();
        if !IntersectRect(&mut clipped, r, &body).as_bool() {
            continue;
        }
        elements.push(Element {
            key: Key::Item(entry.path.clone()),
            parent: Key::Files,
            id: 0,
            name: entry.name.clone(),
            description: entry.path.clone(),
            rect: screen(clipped),
            selected: page.selected.contains(&index),
            expanded: false,
            focusable: true,
        });
    }
    let focus = if GetFocus() == hwnd && a.editing == 0 && a.focus_area == FocusArea::Files {
        page.cursor
            .and_then(|i| a.gallery_library.entries.get(i))
            .map(|e| Key::Item(e.path.clone()))
            .filter(|key| elements.iter().any(|e| &e.key == key))
            .or(Some(Key::Home))
    } else {
        None
    };
    Some((a.tab().view.identity(), Snapshot { elements, focus }))
}

unsafe fn capture_files(a: &App, hwnd: HWND) -> Option<(usize, Snapshot)> {
    let body = a.body();
    let files = a.tab().files.as_ref()?;
    let mut origin = POINT::default();
    if !ClientToScreen(hwnd, &mut origin).as_bool() {
        return None;
    }
    let screen = |mut r: RECT| {
        OffsetRect(&mut r, origin.x, origin.y);
        r
    };
    let root = Element {
        key: Key::Home,
        parent: Key::Home,
        id: 0,
        name: a.tab().title.clone(),
        description: a.tab().path.clone(),
        rect: screen(body),
        selected: false,
        expanded: true,
        focusable: true,
    };
    let mut elements = vec![
        root.clone(),
        Element {
            key: Key::Files,
            parent: Key::Home,
            name: "Файлы".into(),
            ..root
        },
    ];
    for (rect, id) in &a.hits {
        let Some(index) = id
            .strip_prefix("file:sort:")
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|i| *i < 4)
        else {
            continue;
        };
        elements.push(Element {
            key: Key::Column(index),
            parent: Key::Files,
            id: 0,
            name: ["Имя", "Дата изменения", "Тип", "Размер"][index].into(),
            description: String::new(),
            rect: screen(*rect),
            selected: false,
            expanded: false,
            focusable: true,
        });
    }
    for (index, rect) in files.page.visible() {
        let Some(entry) = files.model.entries.get(*index) else {
            continue;
        };
        let mut clipped = RECT::default();
        if !IntersectRect(&mut clipped, rect, &body).as_bool() {
            continue;
        }
        let path = entry.path.to_string_lossy().into_owned();
        elements.push(Element {
            key: Key::Item(path.clone()),
            parent: Key::Files,
            id: 0,
            name: entry.label.clone(),
            description: path.clone(),
            rect: screen(clipped),
            selected: files.page.selected.contains(index),
            expanded: false,
            focusable: true,
        });
        if let Some(check) = files.page.checkbox_rect(*index) {
            let mut clipped_check = RECT::default();
            if IntersectRect(&mut clipped_check, &check, &files.page.content_bounds()).as_bool() {
                elements.push(Element {
                    key: Key::Checkbox(path.clone()),
                    parent: Key::Item(path.clone()),
                    id: 0,
                    name: format!("Выбрать {}", entry.label),
                    description: path,
                    rect: screen(clipped_check),
                    selected: files.page.selected.contains(index),
                    expanded: false,
                    focusable: true,
                });
            }
        }
    }
    let focus = if GetFocus() == hwnd && a.editing == 0 && a.focus_area == FocusArea::Files {
        files
            .page
            .cursor
            .and_then(|i| files.model.entries.get(i))
            .map(|e| Key::Item(e.path.to_string_lossy().into_owned()))
            .filter(|key| elements.iter().any(|e| &e.key == key))
            .or(Some(Key::Home))
    } else {
        None
    };
    Some((a.tab().view.identity(), Snapshot { elements, focus }))
}
