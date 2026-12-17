//! Bound Shell layout work during high-rate wheel bursts. The first detent is
//! immediate; subsequent deltas share a short frame, without dropping distance.
use super::*;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Wheel {
    pending: Option<MSG>,
    last: Option<Instant>,
}

impl Wheel {
    pub unsafe fn cancel(&mut self, frame: HWND) {
        KillTimer(Some(frame), 10);
        self.pending = None;
        self.last = None;
    }

    pub unsafe fn accept(&mut self, frame: HWND, message: &MSG) -> bool {
        let now = Instant::now();
        let delta = (message.wParam.0 >> 16) as i16 as i32;
        if let Some(previous) = &mut self.pending {
            let old = (previous.wParam.0 >> 16) as i16 as i32;
            if previous.hwnd == message.hwnd
                && previous.wParam.0 & 0xffff == message.wParam.0 & 0xffff
                && old.signum() == delta.signum()
                && (old + delta).abs() <= i16::MAX as i32
            {
                previous.wParam =
                    WPARAM((message.wParam.0 & 0xffff) | (((old + delta) as u16 as usize) << 16));
                previous.lParam = message.lParam;
                return true;
            }
            self.flush(frame);
        }
        if self
            .last
            .is_some_and(|at| now.duration_since(at) < Duration::from_millis(32))
        {
            self.pending = Some(*message);
            let elapsed = now.duration_since(self.last.unwrap()).as_millis() as u32;
            SetTimer(Some(frame), 10, (32 - elapsed).max(1), None);
            true
        } else {
            self.last = Some(now);
            false
        }
    }

    pub unsafe fn flush(&mut self, frame: HWND) {
        KillTimer(Some(frame), 10);
        if let Some(message) = self.pending.take() {
            if IsWindow(Some(message.hwnd)).as_bool() && IsChild(frame, message.hwnd).as_bool() {
                DispatchMessageW(&message);
                self.last = Some(Instant::now());
            }
        }
    }
}
