//! A local waitable timer for lifting. Do not change system-wide timer precision.
//! Real messages (including a click to stop) stay on the same UI thread.
use super::*;
use std::ptr::null;
use windows_sys::Win32::{
    Foundation::{HANDLE, WAIT_OBJECT_0},
    System::Threading::{
        CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CancelWaitableTimer, CreateWaitableTimerExW,
        SetWaitableTimer, TIMER_ALL_ACCESS,
    },
};

#[derive(Default)]
pub(super) struct LiftClock {
    timer: HANDLE,
    period: i32,
    unavailable: bool,
}

impl LiftClock {
    fn arm(&mut self, period: i32) -> bool {
        if self.unavailable {
            return false;
        }
        if !self.timer.is_null() && self.period == period {
            return true;
        }
        self.disarm();
        self.period = period;
        unsafe {
            self.timer = CreateWaitableTimerExW(
                null(),
                null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            );
            let first = -i64::from(period) * 10_000;
            if self.timer.is_null()
                || SetWaitableTimer(self.timer, &first, period, None, null(), 0) == 0
            {
                self.disarm();
                self.unavailable = true;
                return false;
            }
        }
        true
    }

    fn disarm(&mut self) {
        if !self.timer.is_null() {
            unsafe {
                CancelWaitableTimer(self.timer);
                CloseHandle(self.timer);
            }
            self.timer = null_mut();
        }
    }

    pub(super) fn next(&mut self, hwnd: HWND, msg: &mut MSG, period: Option<i32>) -> bool {
        unsafe {
            if period.is_none() {
                self.disarm();
            } else if period.is_some_and(|ms| self.arm(ms)) {
                loop {
                    if PeekMessageW(msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                        if msg.message == WM_TIMER && msg.hwnd == hwnd {
                            // Consume the coarse timer to avoid a second tick
                            // immediately releasing a press on the same frame.
                            continue;
                        }
                        return msg.message != WM_QUIT;
                    }
                    let event = MsgWaitForMultipleObjectsEx(
                        1,
                        &self.timer,
                        64,
                        QS_ALLINPUT,
                        MWMO_INPUTAVAILABLE,
                    );
                    if event == WAIT_OBJECT_0 {
                        *msg = MSG {
                            hwnd,
                            message: WM_TIMER,
                            wParam: 1,
                            ..Default::default()
                        };
                        return true;
                    }
                    if event != WAIT_OBJECT_0 + 1 {
                        self.disarm();
                        self.unavailable = true;
                        break;
                    }
                }
            }
            // Normal controls and systems without a high-resolution timer
            // continue using the regular Windows message loop.
            GetMessageW(msg, null_mut(), 0, 0) > 0
        }
    }
}

impl Drop for LiftClock {
    fn drop(&mut self) {
        self.disarm();
    }
}

#[test]
fn lifting_clock_yields_to_panel_messages_and_disarms_after_lifting() {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    let mut clock = LiftClock::default();
    let mut msg = MSG::default();
    unsafe {
        // Prime this test thread's private queue. Never post to a game window.
        PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
        for period in [Some(8), Some(4), None, Some(8), None] {
            let tag = WM_APP + 84;
            assert_ne!(PostThreadMessageW(GetCurrentThreadId(), tag, 0, 0), 0);
            assert!(clock.next(null_mut(), &mut msg, period));
            assert_eq!(msg.message, tag);
            if period.is_none() {
                assert!(clock.timer.is_null());
            }
        }
    }
}
