use super::*;
use windows::Win32::UI::Accessibility::*;

pub const CHANGED: u32 = WM_APP + 51;
thread_local! { static OWNER: std::cell::Cell<HWND> = const { std::cell::Cell::new(HWND(std::ptr::null_mut())) }; }

unsafe extern "system" fn changed(
    _: HWINEVENTHOOK,
    _: u32,
    window: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    OWNER.with(|owner| {
        let frame = owner.get();
        if !frame.is_invalid()
            && !window.is_invalid()
            && window != frame
            && GetAncestor(window, GA_ROOT) == frame
        {
            let _ = PostMessageW(Some(frame), CHANGED, WPARAM(0), LPARAM(0));
        }
    });
}

pub struct Observer(Vec<HWINEVENTHOOK>);
impl Drop for Observer {
    fn drop(&mut self) {
        for hook in &self.0 {
            unsafe {
                UnhookWinEvent(*hook);
            }
        }
        OWNER.with(|owner| owner.set(HWND::default()));
    }
}

pub unsafe fn start(frame: HWND) -> Observer {
    OWNER.with(|owner| owner.set(frame));
    let mut process = 0;
    GetWindowThreadProcessId(frame, Some(&mut process));
    let mut hooks = Vec::new();
    for (first, last) in [
        (EVENT_OBJECT_SELECTION, EVENT_OBJECT_SELECTIONWITHIN),
        (EVENT_OBJECT_REORDER, EVENT_OBJECT_REORDER),
    ] {
        let hook = SetWinEventHook(
            first,
            last,
            None,
            Some(changed),
            process,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        if !hook.is_invalid() {
            hooks.push(hook);
        }
    }
    Observer(hooks)
}
