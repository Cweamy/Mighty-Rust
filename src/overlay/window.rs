use super::*;

pub(super) const CLASS: *const u16 = w!("MightyRustBubble");
pub(super) const TITLE_TEXT: *const u16 = w!("Cream's Macro");
const WAITING: *const u16 = w!("MightyRustWaiting");

// winresource assigns the application icon resource ID 1.
unsafe fn icon(size: i32) -> HICON {
    LoadImageW(
        GetModuleHandleW(null_mut()),
        std::ptr::without_provenance(1),
        IMAGE_ICON,
        size,
        size,
        LR_SHARED,
    )
}

pub(super) unsafe fn draw_logo(dc: HDC, x: i32, y: i32, size: i32) {
    DrawIconEx(dc, x, y, icon(size), size, size, 0, null_mut(), DI_NORMAL);
}

pub(super) unsafe fn create(game: HWND) -> io::Result<HWND> {
    let waiting = game.is_null();
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        hInstance: GetModuleHandleW(null_mut()),
        lpszClassName: if waiting { WAITING } else { CLASS },
        lpfnWndProc: if waiting { Some(wait_proc) } else { Some(proc) },
        hIcon: icon(GetSystemMetrics(SM_CXICON)),
        hIconSm: icon(GetSystemMetrics(SM_CXSMICON)),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        ..Default::default()
    };
    if RegisterClassExW(&class) == 0 {
        return Err(io::Error::last_os_error());
    }
    let (extra, style, x, width, height) = if waiting {
        (
            0,
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            CW_USEDEFAULT,
            360,
            162,
        )
    } else {
        (WS_EX_LAYERED, WS_POPUP, 0, W, H)
    };
    // The overlay is owned by Roblox for stacking, but has its own taskbar button.
    let hwnd = CreateWindowExW(
        WS_EX_APPWINDOW | extra,
        class.lpszClassName,
        TITLE_TEXT,
        style,
        x,
        0,
        width,
        height,
        game,
        null_mut(),
        class.hInstance,
        null_mut(),
    );
    if hwnd.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(hwnd)
    }
}

unsafe extern "system" fn wait_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_PAINT {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut r = RECT::default();
        GetClientRect(hwnd, &mut r);
        fill(dc, 0, 0, r.right, r.bottom, 0x101010);
        let mid = r.right / 2;
        let y = r.bottom / 2;
        draw_logo(dc, mid - 16, y - 40, 32);
        label(dc, mid, y + 9, "Waiting for Roblox", 18, 0xeeeeee);
        centered_label(
            dc,
            mid,
            y + 32,
            312,
            "Join a game in the desktop player.",
            14,
            0xababab,
        );
        EndPaint(hwnd, &ps);
        return 0;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

pub(crate) fn wait_for_player() -> io::Result<Option<HWND>> {
    unsafe {
        let existing = FindWindowW(WAITING, null_mut());
        if !existing.is_null() {
            ShowWindowAsync(existing, SW_RESTORE);
            SetForegroundWindow(existing);
            return Ok(None);
        }
        let mut game = find_player();
        if !game.is_null() {
            sleep(Duration::from_millis(500));
            if is_player(game) {
                return Ok(Some(game));
            }
        }
        let hwnd = create(null_mut())?;
        ShowWindow(hwnd, SW_SHOW);
        if SetTimer(hwnd, 1, 500, None) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut msg = MSG::default();
        while IsWindow(hwnd) != 0 {
            match GetMessageW(&mut msg, null_mut(), 0, 0) {
                -1 => return Err(io::Error::last_os_error()),
                0 => break,
                _ => {}
            }
            if msg.message == WM_TIMER && msg.hwnd == hwnd {
                let candidate = find_player();
                if !candidate.is_null() && candidate == game {
                    DestroyWindow(hwnd);
                    return Ok(Some(game));
                }
                game = candidate;
            } else {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        Ok(None)
    }
}

#[test]
fn waiting_and_owned_overlay_have_app_icons_and_taskbar_styles() {
    unsafe {
        let waiting = create(null_mut()).unwrap();
        let overlay = create(waiting).unwrap();
        assert_eq!(GetWindow(overlay, GW_OWNER), waiting);
        for hwnd in [waiting, overlay] {
            let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            assert_eq!(
                style & (WS_EX_APPWINDOW | WS_EX_TOOLWINDOW),
                WS_EX_APPWINDOW
            );
            assert_ne!(GetClassLongPtrW(hwnd, GCLP_HICON), 0);
            assert_ne!(GetClassLongPtrW(hwnd, GCLP_HICONSM), 0);
            let mut title = [0u16; 64];
            let len = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
            assert_eq!(String::from_utf16_lossy(&title[..len as usize]), APP_NAME);
        }
        SendMessageW(overlay, WM_ACTIVATE, WA_ACTIVE as usize, 0);
        let mut msg = MSG::default();
        assert_ne!(
            PeekMessageW(&mut msg, overlay, SHOW_DASHBOARD, SHOW_DASHBOARD, PM_REMOVE),
            0
        );
        DestroyWindow(overlay);
        DestroyWindow(waiting);
    }
}
