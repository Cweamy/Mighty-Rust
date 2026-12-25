#![cfg_attr(all(not(test), not(debug_assertions)), windows_subsystem = "windows")]

mod combat;
mod dry_run;
mod eat;
mod lift;
mod overlay;
mod punch_audio;
mod recording;
mod shop;
mod solo;
mod speed;
mod stats;
mod strike;
mod treadmill;
use std::{io, path::Path, ptr::null_mut, thread::sleep, time::Duration};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, LPARAM, RECT},
    Graphics::{Dwm::*, Gdi::*},
    System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    },
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

const FALLBACK: (i32, i32) = (800, 599);

fn is_player(hwnd: HWND) -> bool {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 {
            return false;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        Path::new(&path)
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("RobloxPlayerBeta.exe"))
    }
}

unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> i32 {
    unsafe {
        if IsWindowVisible(hwnd) != 0
            && GetWindow(hwnd, GW_OWNER).is_null()
            && GetWindowTextLengthW(hwnd) > 0
            && is_player(hwnd)
        {
            *(data as *mut HWND) = hwnd;
            return 0;
        }
    }
    1
}

fn find_player() -> HWND {
    let mut hwnd: HWND = null_mut();
    unsafe {
        EnumWindows(Some(visit), (&mut hwnd as *mut HWND) as LPARAM);
    }
    hwnd
}

fn dimensions(hwnd: HWND) -> io::Result<((i32, i32), (i32, i32))> {
    let mut outer = RECT::default();
    let mut client = RECT::default();
    unsafe {
        if GetWindowRect(hwnd, &mut outer) == 0 || GetClientRect(hwnd, &mut client) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let border = (
        outer.right - outer.left - client.right,
        outer.bottom - outer.top - client.bottom,
    );
    Ok(((client.right, client.bottom), border))
}

fn corner(hwnd: HWND) -> io::Result<(i32, i32)> {
    unsafe {
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        // Account for invisible resize borders around the visible frame.
        let mut outer = RECT::default();
        let mut frame = RECT::default();
        let mut x = monitor.rcWork.left;
        let mut y = monitor.rcWork.top;
        if GetWindowRect(hwnd, &mut outer) != 0
            && DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&mut frame as *mut RECT).cast(),
                size_of::<RECT>() as u32,
            ) == 0
        {
            x += outer.left - frame.left;
            y += outer.top - frame.top;
        }
        Ok((x, y))
    }
}

fn fullscreen_geometry(style: u32, client: (i32, i32), monitor: (i32, i32)) -> bool {
    style & (WS_CAPTION | WS_THICKFRAME) == 0 && client == monitor
}

fn is_fullscreen(hwnd: HWND) -> bool {
    unsafe {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
            return false;
        }
        let m = info.rcMonitor;
        dimensions(hwnd).is_ok_and(|(client, _)| {
            fullscreen_geometry(
                GetWindowLongW(hwnd, GWL_STYLE) as u32,
                client,
                (m.right - m.left, m.bottom - m.top),
            )
        })
    }
}

fn ensure_windowed(hwnd: HWND) -> io::Result<()> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    // Restoring a minimized game can reveal either F11 or maximized mode.
    let mut sent_f11 = false;
    let mut restore_at = std::time::Instant::now();
    let mut stable = 0;
    for _ in 0..100 {
        unsafe {
            if IsWindow(hwnd) == 0 {
                return Err(io::Error::other("Roblox window closed"));
            }
            if IsIconic(hwnd) == 0 && is_fullscreen(hwnd) {
                stable = 0;
                if !sent_f11 && is_player(hwnd) {
                    if GetForegroundWindow() != hwnd {
                        SetForegroundWindow(hwnd);
                    }
                    sleep(Duration::from_millis(60));
                    if GetForegroundWindow() == hwnd
                        && is_fullscreen(hwnd)
                        && [VK_F11, VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
                            .iter()
                            .all(|&key| GetAsyncKeyState(key as i32) >= 0)
                    {
                        keybd_event(VK_F11 as u8, 0x57, 0, 0);
                        sleep(Duration::from_millis(70));
                        keybd_event(VK_F11 as u8, 0x57, KEYEVENTF_KEYUP, 0);
                        sent_f11 = true;
                        sleep(Duration::from_millis(250));
                    }
                }
            } else if IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 {
                stable = 0;
                if std::time::Instant::now() >= restore_at {
                    PostMessageW(hwnd, WM_SYSCOMMAND, SC_RESTORE as usize, 0);
                    restore_at = std::time::Instant::now() + Duration::from_millis(500);
                }
            } else if GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME != 0 {
                stable += 1;
                if stable >= 3 {
                    return Ok(());
                }
            } else {
                stable = 0;
            }
        }
        sleep(Duration::from_millis(40));
    }
    Err(io::Error::other(
        "Roblox did not return to windowed mode. Focus Roblox and relaunch Mighty Rust.",
    ))
}

fn resize(hwnd: HWND) -> io::Result<()> {
    ensure_windowed(hwnd)?;
    unsafe {
        let (_, (dx, dy)) = dimensions(hwnd)?;
        // Windows reports tracking limits in outer-window pixels.
        let mut info = MINMAXINFO::default();
        let ok = SendMessageTimeoutW(
            hwnd,
            WM_GETMINMAXINFO,
            0,
            (&mut info as *mut MINMAXINFO) as LPARAM,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            1500,
            null_mut(),
        );
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let min = (info.ptMinTrackSize.x - dx, info.ptMinTrackSize.y - dy);
        let target = if min.0 > 0 && min.1 > 0 {
            min
        } else {
            FALLBACK
        };
        println!("Requested game area: {} x {}", target.0, target.1);
        let (x, y) = corner(hwnd)?;
        let visible = IsWindowVisible(hwnd) != 0;
        if SetWindowPos(
            hwnd,
            HWND_TOP,
            x,
            y,
            target.0 + dx,
            target.1 + dy,
            if visible {
                SWP_SHOWWINDOW
            } else {
                SWP_NOACTIVATE | SWP_NOZORDER
            },
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        if visible {
            SetForegroundWindow(hwnd);
        }
        sleep(Duration::from_millis(250));
        if visible && GetForegroundWindow() != hwnd {
            // Raise the window without leaving it pinned above other apps.
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            if SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags) != 0
                && SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags) == 0
            {
                return Err(io::Error::last_os_error());
            }
            println!("Windows kept keyboard focus in another app.");
        }
        let (actual, _) = dimensions(hwnd)?;
        println!("Measured game area: {} x {} pixels", actual.0, actual.1);
        if actual != target {
            println!("The window adjusted the requested size.");
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    unsafe {
        if SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_null() {
            return Err(io::Error::last_os_error());
        }
    }
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [flag, pid] = args.as_slice()
        && flag == "--punch-audio"
    {
        return punch_audio::helper(pid.parse().unwrap_or(0));
    }
    if !args.is_empty() {
        // The GUI release normally has no console. Keep CLI diagnostics
        // visible when launched from a terminal and preserve redirected output.
        #[cfg(all(not(test), not(debug_assertions)))]
        unsafe {
            use windows_sys::Win32::System::Console::*;
            let output = GetStdHandle(STD_OUTPUT_HANDLE);
            if output.is_null() || output == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
                AttachConsole(ATTACH_PARENT_PROCESS);
            }
        }
        return dry_run::run(&args);
    }
    match overlay::launch() {
        overlay::Launch::Start => {}
        overlay::Launch::Occupied => return Ok(()),
        overlay::Launch::Replayed => {
            let game = find_player();
            if !game.is_null() {
                return resize(game);
            }
            return Ok(());
        }
    }
    println!("Mighty Rust - waiting for Roblox Player (Ctrl+C to cancel)");
    loop {
        let hwnd = find_player();
        if !hwnd.is_null() {
            sleep(Duration::from_millis(500));
            if is_player(hwnd) {
                resize(hwnd)?;
                return overlay::run(hwnd);
            }
        }
        sleep(Duration::from_millis(500));
    }
}

#[test]
fn resize_window_with_title_bar() {
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            windows_sys::w!("STATIC"),
            windows_sys::w!("Resize test"),
            WS_OVERLAPPEDWINDOW,
            120,
            130,
            1250,
            900,
            null_mut(),
            null_mut(),
            null_mut(),
            std::ptr::null(),
        );
        assert!(!hwnd.is_null());
        let result = resize(hwnd);
        let measured = dimensions(hwnd);
        let mut rect = RECT::default();
        assert_ne!(GetWindowRect(hwnd, &mut rect), 0);
        let expected = corner(hwnd).unwrap();
        DestroyWindow(hwnd);
        assert_eq!((rect.left, rect.top), expected);
        result.unwrap();
        assert_eq!(measured.unwrap().0, FALLBACK);
    }
}

#[test]
fn distinguish_f11_from_maximized_or_borderless_popup() {
    let screen = (2560, 1080);
    assert!(fullscreen_geometry(0x16000000, screen, screen));
    assert!(!fullscreen_geometry(0x17cf0000, (2560, 1009), screen));
    assert!(!fullscreen_geometry(0x16cf0000, screen, screen));
    assert!(!fullscreen_geometry(0x16000000, (800, 599), screen));
}
