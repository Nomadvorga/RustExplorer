use super::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use windows::{
    core::{implement, Ref, BOOL, HRESULT},
    Win32::{Foundation::*, System::Com::*},
};

struct Apartment;
impl Apartment {
    fn new() -> Self {
        crate::popup::tests::require_hidden_desktop();
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap();
        }
        Self
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

unsafe fn items() -> IShellItemArray {
    let folder: IShellItem = SHCreateItemFromParsingName(
        &HSTRING::from(std::env::temp_dir().to_string_lossy().as_ref()),
        None,
    )
    .unwrap();
    SHCreateShellItemArrayFromShellItem(&folder).unwrap()
}

#[derive(Default)]
struct State {
    value: Cell<u32>,
    fail: Cell<bool>,
    invoked: Cell<u32>,
    enumerated: Cell<u32>,
    children: RefCell<Vec<IExplorerCommand>>,
    flags: Cell<u32>,
}

#[implement(IExplorerCommand)]
struct Command {
    state: Rc<State>,
}
impl IExplorerCommand_Impl for Command_Impl {
    fn GetTitle(&self, _: Ref<'_, IShellItemArray>) -> Result<PWSTR> {
        let title: Vec<u16> = "&Installed command".encode_utf16().chain([0]).collect();
        unsafe {
            let data = CoTaskMemAlloc(title.len() * 2).cast::<u16>();
            if data.is_null() {
                return Err(E_OUTOFMEMORY.into());
            }
            std::ptr::copy_nonoverlapping(title.as_ptr(), data, title.len());
            Ok(PWSTR(data))
        }
    }
    fn GetIcon(&self, _: Ref<'_, IShellItemArray>) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
    fn GetToolTip(&self, _: Ref<'_, IShellItemArray>) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
    fn GetCanonicalName(&self) -> Result<GUID> {
        Ok(GUID::zeroed())
    }
    fn GetState(&self, _: Ref<'_, IShellItemArray>, _: BOOL) -> Result<u32> {
        if self.state.fail.get() {
            Err(E_FAIL.into())
        } else {
            Ok(self.state.value.get())
        }
    }
    fn Invoke(&self, _: Ref<'_, IShellItemArray>, _: Ref<'_, IBindCtx>) -> Result<()> {
        self.state.invoked.set(self.state.invoked.get() + 1);
        Ok(())
    }
    fn GetFlags(&self) -> Result<u32> {
        Ok(self.state.flags.get())
    }
    fn EnumSubCommands(&self) -> Result<IEnumExplorerCommand> {
        self.state.enumerated.set(self.state.enumerated.get() + 1);
        if self.state.children.borrow().is_empty() {
            return Err(E_NOTIMPL.into());
        }
        Ok(Enumerator {
            children: self.state.children.borrow().clone(),
            position: Cell::new(0),
        }
        .into())
    }
}

#[implement(IEnumExplorerCommand)]
struct Enumerator {
    children: Vec<IExplorerCommand>,
    position: Cell<usize>,
}
impl IEnumExplorerCommand_Impl for Enumerator_Impl {
    fn Next(&self, count: u32, slot: *mut Option<IExplorerCommand>, fetched: *mut u32) -> HRESULT {
        let start = self.position.get();
        let take = (count as usize).min(self.children.len().saturating_sub(start));
        unsafe {
            for index in 0..take {
                slot.add(index)
                    .write(Some(self.children[start + index].clone()));
            }
            if !fetched.is_null() {
                fetched.write(take as u32);
            }
        }
        self.position.set(start + take);
        if take == count as usize {
            S_OK
        } else {
            S_FALSE
        }
    }
    fn Skip(&self, count: u32) -> Result<()> {
        self.position
            .set((self.position.get() + count as usize).min(self.children.len()));
        Ok(())
    }
    fn Reset(&self) -> Result<()> {
        self.position.set(0);
        Ok(())
    }
    fn Clone(&self) -> Result<IEnumExplorerCommand> {
        Ok(Enumerator {
            children: self.children.clone(),
            position: Cell::new(self.position.get()),
        }
        .into())
    }
}

fn command(value: u32) -> (IExplorerCommand, Rc<State>) {
    let state = Rc::new(State::default());
    state.value.set(value);
    (
        Command {
            state: state.clone(),
        }
        .into(),
        state,
    )
}

#[test]
#[ignore = "requires an owned RustParity desktop; use tools/disabled-context-check.ps1"]
fn explorer_disabled_is_visible_hidden_is_omitted_and_ids_keep_com_identity() {
    let _apartment = Apartment::new();
    unsafe {
        let items = items();
        let mut commands = Vec::new();
        for value in [
            0,
            ECS_DISABLED.0,
            ECS_HIDDEN.0,
            ECS_DISABLED.0 | ECS_HIDDEN.0,
            ECS_CHECKED.0,
        ] {
            let (cmd, state) = command(value as u32);
            state.flags.set(ECF_HASSUBCOMMANDS.0 as u32);
            let before = commands.len();
            let result = explorer_row(&cmd, &items, None, &mut commands, &[]);
            if value & ECS_HIDDEN.0 != 0 {
                assert!(result.is_none());
                assert_eq!(commands.len(), before);
            } else {
                let row = result.unwrap();
                assert_eq!(row.title, "Installed command");
                assert_eq!(row.id, format!("ext{before}"));
                assert_eq!(commands[before].command, cmd);
                assert_eq!(row.disabled, value & ECS_DISABLED.0 != 0);
                assert_eq!(row.checked, value & ECS_CHECKED.0 != 0);
                assert!(row.submenu);
                assert_eq!(state.enumerated.get(), if row.disabled { 0 } else { 1 });
            }
        }
        let (failed, state) = command(0);
        state.fail.set(true);
        assert!(explorer_row(&failed, &items, None, &mut commands, &[]).is_none());
    }
}

#[test]
#[ignore = "requires an owned RustParity desktop; use tools/disabled-context-check.ps1"]
fn explorer_invocation_rechecks_disabled_hidden_error_and_ancestor_state() {
    let _apartment = Apartment::new();
    unsafe {
        let items = items();
        let (parent, parent_state) = command(0);
        let (child, child_state) = command(0);
        parent_state.children.borrow_mut().push(child.clone());
        let mut commands = Vec::new();
        let row = explorer_row(&parent, &items, None, &mut commands, &[]).unwrap();
        assert_eq!(row.children.len(), 1);
        assert_eq!(row.children[0].id, "ext1");
        assert_eq!(commands[1].command, child);
        commands[1].invoke(&items).unwrap();
        assert_eq!(child_state.invoked.get(), 1);
        for value in [ECS_DISABLED.0, ECS_HIDDEN.0, ECS_DISABLED.0 | ECS_HIDDEN.0] {
            child_state.value.set(value as u32);
            commands[1].invoke(&items).unwrap();
            child_state.value.set(0);
            parent_state.value.set(value as u32);
            commands[1].invoke(&items).unwrap();
            parent_state.value.set(0);
        }
        child_state.fail.set(true);
        commands[1].invoke(&items).unwrap();
        child_state.fail.set(false);
        parent_state.fail.set(true);
        commands[1].invoke(&items).unwrap();
        parent_state.fail.set(false);
        assert_eq!(child_state.invoked.get(), 1);
        assert_eq!(parent_state.invoked.get(), 0);
        commands[1].invoke(&items).unwrap();
        assert_eq!(child_state.invoked.get(), 2);
    }
}

#[test]
#[ignore = "requires an owned RustParity desktop; use tools/disabled-context-check.ps1"]
fn dynamic_children_retain_disabled_omit_hidden_and_stop_at_128() {
    let _apartment = Apartment::new();
    unsafe {
        let items = items();
        let (parent, state) = command(0);
        let (disabled, disabled_state) = command(ECS_DISABLED.0 as u32);
        let (hidden, _) = command(ECS_HIDDEN.0 as u32);
        let (enabled, _) = command(0);
        state
            .children
            .borrow_mut()
            .extend([disabled.clone(), hidden, enabled.clone()]);
        let mut commands = Vec::new();
        let options = explorer_children(&parent, &items, None, &mut commands, &[]);
        assert_eq!(options.len(), 2);
        assert!(options[0].disabled);
        assert!(!options[1].disabled);
        assert_eq!(options[0].id, "ext0");
        assert_eq!(options[1].id, "ext1");
        assert_eq!(commands[0].command, disabled);
        assert_eq!(commands[1].command, enabled);
        commands[0].invoke(&items).unwrap();
        assert_eq!(disabled_state.invoked.get(), 0);
        state.value.set(ECS_DISABLED.0 as u32);
        let enumerated = state.enumerated.get();
        assert!(explorer_children(&parent, &items, None, &mut commands, &[]).is_empty());
        assert_eq!(state.enumerated.get(), enumerated);
        state.value.set(0);
        state.children.borrow_mut().clear();
        for _ in 0..200 {
            state.children.borrow_mut().push(command(0).0);
        }
        commands.clear();
        assert_eq!(
            explorer_children(&parent, &items, None, &mut commands, &[]).len(),
            128
        );
        assert_eq!(commands.len(), 128);
    }
}

#[implement(IContextMenu)]
struct Classic {
    invoked: Rc<RefCell<Vec<usize>>>,
}
impl IContextMenu_Impl for Classic_Impl {
    fn QueryContextMenu(&self, _: HMENU, _: u32, _: u32, _: u32, _: u32) -> HRESULT {
        S_OK
    }
    fn InvokeCommand(&self, info: *const CMINVOKECOMMANDINFO) -> Result<()> {
        self.invoked
            .borrow_mut()
            .push(unsafe { (*info).lpVerb.0 as usize });
        Ok(())
    }
    fn GetCommandString(&self, _: usize, _: u32, _: *const u32, _: PSTR, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

#[test]
#[ignore = "requires an owned RustParity desktop; use tools/disabled-context-check.ps1"]
fn legacy_rows_keep_disabled_checked_and_original_command_ids() {
    let _apartment = Apartment::new();
    unsafe {
        let called = Rc::new(RefCell::new(Vec::new()));
        let cm: IContextMenu = Classic {
            invoked: called.clone(),
        }
        .into();
        let menu = Menu(CreatePopupMenu().unwrap());
        AppendMenuW(
            menu.0,
            MF_STRING | MF_DISABLED | MF_CHECKED,
            47,
            w!("Installed disabled"),
        )
        .unwrap();
        AppendMenuW(menu.0, MF_STRING, 83, w!("Installed enabled")).unwrap();
        let rows = submenu_rows(&cm, menu.0, 0, None, 0);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, "native47");
        assert!(rows[0].disabled);
        assert!(rows[0].checked);
        assert_eq!(rows[1].id, "native83");
        assert!(!rows[1].disabled);
        invoke_id(HWND::default(), POINT::default(), &cm, menu.0, 47).unwrap();
        invoke_id(HWND::default(), POINT::default(), &cm, menu.0, 83).unwrap();
        assert_eq!(*called.borrow(), vec![82]);
        EnableMenuItem(menu.0, 83, MF_BYCOMMAND | MF_DISABLED);
        invoke_id(HWND::default(), POINT::default(), &cm, menu.0, 83).unwrap();
        assert_eq!(*called.borrow(), vec![82]);
        for id in [0, LAST + 1, 99] {
            invoke_id(HWND::default(), POINT::default(), &cm, menu.0, id).unwrap();
        }
        assert_eq!(*called.borrow(), vec![82]);
    }
}

#[test]
#[ignore = "requires an owned RustParity desktop; use tools/disabled-context-check.ps1"]
fn legacy_disabled_parent_keeps_arrow_and_blocks_child_dispatch() {
    let _apartment = Apartment::new();
    unsafe {
        let called = Rc::new(RefCell::new(Vec::new()));
        let cm: IContextMenu = Classic {
            invoked: called.clone(),
        }
        .into();
        let menu = Menu(CreatePopupMenu().unwrap());
        let sub = CreatePopupMenu().unwrap();
        AppendMenuW(sub, MF_STRING, 31, w!("Child")).unwrap();
        AppendMenuW(
            menu.0,
            MF_STRING | MF_POPUP | MF_DISABLED,
            sub.0 as usize,
            w!("Disabled cascade"),
        )
        .unwrap();
        let rows = submenu_rows(&cm, menu.0, 0, None, 0);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].disabled && rows[0].submenu && rows[0].children.is_empty());
        invoke_id(HWND::default(), POINT::default(), &cm, menu.0, 31).unwrap();
        assert!(called.borrow().is_empty());
        EnableMenuItem(menu.0, 0, MF_BYPOSITION | MF_ENABLED);
        let rows = submenu_rows(&cm, menu.0, 0, None, 0);
        assert_eq!(rows[0].children[0].id, "native31");
        invoke_id(HWND::default(), POINT::default(), &cm, menu.0, 31).unwrap();
        assert_eq!(*called.borrow(), vec![30]);
    }
}

#[test]
#[ignore = "inspects current user's installed commands; run explicitly on an owned hidden desktop"]
fn installed_command_states_match_rendered_rows() {
    let _apartment = Apartment::new();
    unsafe {
        let out = std::path::PathBuf::from(std::env::var_os("RE_UI_OUT").expect("RE_UI_OUT"));
        let fixture = out.join("Installed-image.png");
        let mut pixmap = resvg::tiny_skia::Pixmap::new(96, 64).unwrap();
        pixmap.fill(resvg::tiny_skia::Color::from_rgba8(60, 120, 180, 255));
        pixmap.save_png(&fixture).unwrap();
        let (cm, selection) = path_context(HWND::default(), &out, &[fixture]).unwrap();
        let menu = Menu(CreatePopupMenu().unwrap());
        cm.QueryContextMenu(menu.0, 0, FIRST, LAST, CMF_CANRENAME | CMF_ITEMMENU)
            .unwrap();
        let mut legacy = String::from("position\tid\tstate\tsubmenu\tverb\ttitle\n");
        for position in 0..GetMenuItemCount(Some(menu.0)).max(0) as u32 {
            let info = item(menu.0, position).unwrap();
            legacy.push_str(&format!(
                "{position}\t{}\t{}\t{}\t{}\t{}\n",
                info.wID,
                info.fState.0,
                !info.hSubMenu.is_invalid(),
                verb(&cm, info.wID),
                menu_title(menu.0, position)
            ));
        }
        std::fs::write(out.join("installed-legacy.tsv"), legacy).unwrap();
        let items = selection.unwrap();
        let types = selection_types(&items, false);
        let mut seen = Vec::new();
        let mut report = String::from("class\tverb\tstate\tdisabled\tsubmenu\tid\ttitle\n");
        let mut commands = Vec::new();
        let mut disabled = 0;
        for registered in registered_commands(&types) {
            if seen.contains(&registered.cls) {
                continue;
            }
            seen.push(registered.cls);
            let Ok(cmd) =
                CoCreateInstance::<_, IExplorerCommand>(&registered.cls, None, CLSCTX_ALL)
            else {
                continue;
            };
            if let Ok(initializer) = cmd.cast::<IInitializeCommand>() {
                let _ = initializer.Initialize(&HSTRING::from(&registered.verb), None);
            }
            let state = cmd.GetState(&items, false);
            let row = explorer_row(&cmd, &items, None, &mut commands, &[]);
            if let Some(row) = row {
                let state = state.unwrap();
                assert_eq!(state & ECS_HIDDEN.0 as u32, 0);
                assert_eq!(row.disabled, state & ECS_DISABLED.0 as u32 != 0);
                disabled += usize::from(row.disabled);
                report.push_str(&format!(
                    "{:?}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                    registered.cls,
                    registered.verb,
                    state,
                    row.disabled,
                    row.submenu,
                    row.id,
                    row.title
                ));
            } else if let Ok(state) = state {
                if state & ECS_HIDDEN.0 as u32 != 0 {
                    report.push_str(&format!(
                        "{:?}\t{}\t{}\tomitted\t\t\t\n",
                        registered.cls, registered.verb, state
                    ));
                }
            }
        }
        std::fs::write(out.join("installed-commands.tsv"), report).unwrap();
        println!(
            "Installed commands: {} dispatch identities, {disabled} disabled roots",
            commands.len()
        );
        assert!(!commands.is_empty());
    }
}
