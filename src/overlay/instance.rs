//! A second launch may be a new build, even when its path is unchanged.
use super::*;
use std::{cell::Cell, os::windows::fs::MetadataExt, sync::OnceLock};
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME, WAIT_OBJECT_0},
    System::{
        Threading::{PROCESS_SYNCHRONIZE, WaitForSingleObject},
        Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
    },
};

pub(super) const RELAUNCH: u32 = WM_APP + 2;
const BUSY: usize = 1;
const REPLAYED: usize = 2;
const EXITING: usize = 3;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Launch {
    Start,
    Replayed,
    Occupied,
}

// Cache the timestamp before creating the overlay. Re-reading it on a later
// request would identify the replacement file instead of the running image.
fn build() -> usize {
    static STAMP: OnceLock<usize> = OnceLock::new();
    *STAMP.get_or_init(|| {
        std::env::current_exe()
            .and_then(std::fs::metadata)
            .map_or(0, |m| m.last_write_time() as usize)
    })
}

pub(super) fn build_label() -> &'static str {
    static LABEL: OnceLock<String> = OnceLock::new();
    LABEL.get_or_init(|| {
        let stamp = build() as u64;
        let time = FILETIME {
            dwLowDateTime: stamp as u32,
            dwHighDateTime: (stamp >> 32) as u32,
        };
        let mut utc = SYSTEMTIME::default();
        let mut local = SYSTEMTIME::default();
        if stamp == 0
            || unsafe {
                FileTimeToSystemTime(&time, &mut utc) == 0
                    || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
            }
        {
            return String::new();
        }
        format!(
            "Build {:04}-{:02}-{:02}  {:02}:{:02}:{:02}",
            local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute, local.wSecond
        )
    })
}

thread_local! {
    static READY: Cell<usize> = const { Cell::new(0) };
}

impl Overlay {
    pub(super) fn idle_for_relaunch(&self) -> bool {
        self.stats.active.is_none()
            && !self.solo.running()
            && !self.speed.running()
            && !self.strike.testing()
            && self.lift.mode().is_none()
            && self.treadmill.mode().is_none()
            && !self.combat.testing()
            && !self.combat.evading()
            && !self.eat.busy()
            && !self.recorder.busy()
            && !self.prefs.sending()
            && self.drag.is_none()
            && self.pressed.is_none()
            && self.picking.is_none()
            && self.strike.edit.is_none()
            && self.speed.edit.is_none()
            && self.prefs.editing.is_none()
            && !self.number.active()
            && !self.stop_binding
            && !self.eat.binding
            && !self.replay.binding
            && !self.scrolling.dragging()
    }
}

// Only accept requests in the message wait, never in a nested callback
// while the overlay is preparing a click or modifying a setting.
pub(super) fn wait(ui: &Overlay, next: impl FnOnce() -> bool) -> bool {
    READY.set(if ui.idle_for_relaunch() { build() } else { 0 });
    let more = next();
    READY.set(0);
    more
}

pub(super) unsafe fn reply(hwnd: HWND, requested: usize) -> LRESULT {
    let current = READY.get();
    if current == 0 || requested < current {
        return BUSY as LRESULT;
    }
    if current == requested {
        return if PostMessageW(hwnd, REPLAY, 0, 0) != 0 {
            REPLAYED
        } else {
            BUSY
        } as LRESULT;
    }
    // Leave through the ordinary shutdown path, including the stats save.
    READY.set(0);
    PostQuitMessage(0);
    EXITING as LRESULT
}

unsafe fn request(hwnd: HWND, stamp: usize) -> Launch {
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
    if process.is_null() {
        return Launch::Occupied;
    }
    let mut answer = 0;
    let ok = SendMessageTimeoutW(
        hwnd,
        RELAUNCH,
        stamp,
        0,
        SMTO_BLOCK | SMTO_ABORTIFHUNG,
        1500,
        &mut answer,
    );
    let result = match (ok != 0, answer) {
        (true, REPLAYED) => Launch::Replayed,
        (true, EXITING) if WaitForSingleObject(process, 3000) == WAIT_OBJECT_0 => Launch::Start,
        (true, 0) => {
            // Legacy copies interpret the original REPLAY message as "open
            // dashboard" and cannot report whether an input is in progress.
            MessageBoxW(
                null_mut(),
                w!(
                    "An older copy is running. Press a key to stop training, close the macro with its red button, then reopen it."
                ),
                window::TITLE_TEXT,
                MB_OK | MB_ICONINFORMATION,
            );
            Launch::Occupied
        }
        _ => Launch::Occupied,
    };
    CloseHandle(process);
    result
}

pub(crate) fn launch() -> Launch {
    let stamp = build();
    unsafe {
        // Match v0.1.0 too, even though its window title was different.
        let existing = FindWindowW(window::CLASS, null_mut());
        if existing.is_null() {
            Launch::Start
        } else {
            request(existing, stamp)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    const FINISH_TEST: u32 = WM_APP + 40;

    #[test]
    fn launching_again_leaves_unfinished_settings_alone() {
        let mut ui = Overlay::new(null_mut(), 800).unwrap();
        assert!(ui.idle_for_relaunch());
        ui.strike.edit = Some((0, "12".to_string()));
        assert!(!ui.idle_for_relaunch());
        ui.strike.edit = None;
        ui.prefs.editing = Some("3".to_string());
        assert!(!ui.idle_for_relaunch());
        ui.prefs.editing = None;
        ui.eat.binding = true;
        assert!(!ui.idle_for_relaunch());
        ui.eat.binding = false;
        ui.picking = Some(Shop::Solo);
        assert!(!ui.idle_for_relaunch());
        assert!(build_label().starts_with("Build "));
    }

    // A message-only window with a private class lets us exercise the actual
    // Win32 requests without discovering, resizing or clicking Roblox.
    unsafe fn child_window() {
        let class = w!("MightyRustTestInstance");
        let instance = GetModuleHandleW(null_mut());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            lpszClassName: class,
            hInstance: instance,
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&wc), 0);
        let hwnd = CreateWindowExW(
            0,
            class,
            class,
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            instance,
            null_mut(),
        );
        assert!(!hwnd.is_null());
        let mut ui = Overlay::new(null_mut(), 800).unwrap();
        ui.solo.start(false);
        assert!(!ui.idle_for_relaunch());
        assert_ne!(SetTimer(hwnd, 1, 6000, None), 0);
        println!("\nwindow={}", hwnd as usize);
        let mut msg = MSG::default();
        while wait(&ui, || GetMessageW(&mut msg, null_mut(), 0, 0) > 0) {
            match msg.message {
                FINISH_TEST => {
                    ui.solo.cancel(null_mut(), true, false);
                    assert!(ui.idle_for_relaunch());
                    println!("idle");
                }
                REPLAY => println!("replayed"),
                WM_TIMER => panic!("Timed out waiting for test launcher"),
                _ => {
                    DispatchMessageW(&msg);
                }
            }
        }
        DestroyWindow(hwnd);
    }

    #[test]
    fn handoff_between_isolated_copies() {
        const SUBPROCESS: &str = "MIGHTY_RUST_TEST_INSTANCE_CHILD";
        if std::env::var_os(SUBPROCESS).is_some() {
            unsafe { child_window() };
            return;
        }
        let dir = std::env::temp_dir().join(format!("mighty-rust-handoff-{}", std::process::id()));
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "overlay::instance::tests::handoff_between_isolated_copies",
                "--nocapture",
            ])
            .env(SUBPROCESS, "1")
            .env("LOCALAPPDATA", &dir)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap())
            .lines()
            .map_while(Result::ok);
        let hwnd = out
            .find_map(|line| line.strip_prefix("window=")?.parse::<usize>().ok())
            .unwrap() as HWND;
        let current = build();
        assert_ne!(current, 0);
        unsafe {
            assert_eq!(request(hwnd, current), Launch::Occupied);
            assert_eq!(request(hwnd, current + 1), Launch::Occupied);
            assert_ne!(PostMessageW(hwnd, FINISH_TEST, 0, 0), 0);
            assert!(out.any(|line| line == "idle"));
            assert_eq!(request(hwnd, current - 1), Launch::Occupied);
            assert_eq!(request(hwnd, current), Launch::Replayed);
            assert!(out.any(|line| line == "replayed"));
            assert_eq!(request(hwnd, current + 1), Launch::Start);
        }
        assert!(child.wait().unwrap().success());
        let _ = std::fs::remove_dir(dir.join("MightyRust"));
        let _ = std::fs::remove_dir(dir);
    }
}
