use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FocusArea {
    Files,
    Header,
    Status,
    Tabs,
    Tree,
}

impl FocusArea {
    pub(super) fn in_view(self) -> bool {
        matches!(self, Self::Files | Self::Header)
    }
}

impl App {
    unsafe fn focus_area(&mut self, area: FocusArea) {
        self.end_edit();
        self.focus_area = area;
        if area.in_view() && !self.tab().custom_view() {
            self.tab().view.focus();
        } else {
            if area == FocusArea::Tree {
                self.side.focus(&self.tabs[self.index].path);
            }
            SetFocus(Some(self.h));
        }
        self.redraw();
    }

    pub(super) unsafe fn cycle_focus(&mut self, reverse: bool, msg: &MSG) {
        use FocusArea::*;
        let areas = [Files, Header, Status, Tabs, Tree];
        let mut index = areas
            .iter()
            .position(|&a| a == self.focus_area)
            .unwrap_or(0);
        let step = if reverse { areas.len() - 1 } else { 1 };
        let next = loop {
            index = (index + step) % areas.len();
            match areas[index] {
                Header if !self.details_mode || (self.tab().custom_view() && !self.on_files()) => {
                    continue
                }
                Status if self.tab().custom_view() && !self.on_files() => continue,
                Tree if !self.side_visible => continue,
                area => break area,
            }
        };
        if self.focus_area == Header && next == Files && !self.on_files() {
            self.focus_area = Files;
            let mut event = *msg;
            event.hwnd = GetFocus();
            if !self.tab().view.translate(&event) {
                DispatchMessageW(&event);
            }
            return;
        }
        self.focus_area(next);
        // We already handled the direction. Within the Shell view, moving from
        // the focused file to the sorted column is always a forward F6.
        if next == Header && !self.on_files() {
            let mut event = *msg;
            event.hwnd = GetFocus();
            let mut saved = [0; 256];
            let restore = reverse && GetKeyboardState(&mut saved).is_ok();
            if restore {
                let mut keys = saved;
                for key in [VK_SHIFT, VK_LSHIFT, VK_RSHIFT] {
                    keys[key.0 as usize] &= 0x7f;
                }
                SetKeyboardState(&keys);
            }
            if !self.tab().view.translate(&event) {
                DispatchMessageW(&event);
            }
            if restore {
                SetKeyboardState(&saved);
            }
        }
    }

    pub(super) unsafe fn area_key(&mut self, key: VIRTUAL_KEY) -> bool {
        use FocusArea::*;
        match self.focus_area {
            Header if self.on_files() => {
                let file = self.tabs[self.index].files.as_mut().unwrap();
                match key {
                    VK_LEFT => file.header = (file.header + 3) % 4,
                    VK_RIGHT => file.header = (file.header + 1) % 4,
                    VK_SPACE | VK_RETURN => {
                        let id =
                            format!("file:sort:{}", crate::files::detail_header_id(file.header));
                        self.files_action(&id);
                    }
                    VK_ESCAPE => self.focus_area(Files),
                    _ => return false,
                }
                self.redraw();
            }
            // The Shell owns the column filter and its Escape handling.
            Files | Header => return false,
            _ if key == VK_ESCAPE => self.focus_area(Files),
            Status => {
                let details = match key {
                    VK_LEFT | VK_UP => true,
                    VK_RIGHT | VK_DOWN => false,
                    VK_SPACE | VK_RETURN => self.details_mode,
                    _ => return false,
                };
                self.action(if details { "details" } else { "icons" }, POINT::default());
                self.tick();
                self.focus_area(Status);
            }
            Tabs => {
                let n = self.tabs.len();
                match key {
                    VK_LEFT => self.switch((self.index + n - 1) % n),
                    VK_RIGHT => self.switch((self.index + 1) % n),
                    VK_HOME => self.switch(0),
                    VK_END => self.switch(n - 1),
                    VK_DELETE => self.close(self.index),
                    VK_RETURN | VK_SPACE => {
                        self.focus_area(Files);
                        return true;
                    }
                    _ => return false,
                }
                self.focus_area(Tabs);
            }
            Tree => {
                if !matches!(
                    key,
                    VK_UP
                        | VK_DOWN
                        | VK_LEFT
                        | VK_RIGHT
                        | VK_HOME
                        | VK_END
                        | VK_PRIOR
                        | VK_NEXT
                        | VK_ADD
                        | VK_SUBTRACT
                        | VK_RETURN
                        | VK_SPACE
                ) {
                    return false;
                }
                if let Some(path) = self.side.key(key) {
                    self.go(path, 0);
                    self.focus_area = Tree;
                    SetFocus(Some(self.h));
                }
                self.redraw();
            }
        }
        true
    }
}
