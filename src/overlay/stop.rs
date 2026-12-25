//! A one-bit stop signal. Subscribe only for an active run or test and
//! discard keyboard input outside Roblox. No text is recorded or blocked.
use super::*;
use windows_sys::Win32::UI::Input::*;

#[derive(Default)]
pub(super) struct StopKeys {
    chord: ReplayChord,
    armed: bool,
    failed: bool,
}
impl StopKeys {
    pub fn arm(&mut self, hwnd: HWND, enabled: bool) -> bool {
        if self.armed == enabled {
            self.failed = false;
            return true;
        }
        if self.failed {
            return false;
        }
        let keyboard = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 6,
            dwFlags: if enabled {
                RIDEV_INPUTSINK
            } else {
                RIDEV_REMOVE
            },
            hwndTarget: if enabled { hwnd } else { null_mut() },
        };
        if unsafe { RegisterRawInputDevices(&keyboard, 1, size_of::<RAWINPUTDEVICE>() as u32) } == 0
        {
            self.failed = true;
            return false;
        }
        self.chord = ReplayChord::default();
        self.armed = enabled;
        true
    }
    pub fn pressed(
        &mut self,
        data: LPARAM,
        game: HWND,
        exempt: Option<replay::Shortcut>,
        binding: Option<u16>,
    ) -> bool {
        if !self.armed || unsafe { GetForegroundWindow() != game } {
            return false;
        }
        let mut event = RAWINPUT::default();
        let mut size = size_of::<RAWINPUT>() as u32;
        let read = unsafe {
            GetRawInputData(
                data as HRAWINPUT,
                RID_INPUT,
                (&mut event as *mut RAWINPUT).cast(),
                &mut size,
                size_of::<RAWINPUTHEADER>() as u32,
            )
        };
        if read == u32::MAX
            || read < (size_of::<RAWINPUTHEADER>() + size_of::<RAWKEYBOARD>()) as u32
            || event.header.dwType != RIM_TYPEKEYBOARD
        {
            return false;
        }
        let k = unsafe { event.data.keyboard };
        self.chord.filtered(k, exempt, binding)
    }
}

// Modifiers in a configured shortcut cancel only if released on their own.
// Keep just a modifier mask and a match flag. Never buffer typed keys.
#[derive(Default)]
struct ReplayChord {
    held: u8,
    matched: bool,
}
impl ReplayChord {
    fn filtered(
        &mut self,
        k: RAWKEYBOARD,
        exempt: Option<replay::Shortcut>,
        binding: Option<u16>,
    ) -> bool {
        if let Some(key) = binding {
            return (k.VKey == key || k.VKey == 27) && self.stop(k, None);
        }
        self.stop(k, exempt)
    }
    fn stop(&mut self, k: RAWKEYBOARD, exempt: Option<replay::Shortcut>) -> bool {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        if k.ExtraInformation == crate::eat::windows::MACRO_INPUT as u32
            || matches!(k.VKey, 255 | 0)
        {
            return false;
        }
        let down = matches!(k.Message, WM_KEYDOWN | WM_SYSKEYDOWN);
        let up = matches!(k.Message, WM_KEYUP | WM_SYSKEYUP);
        let Some(key) = exempt else {
            return down;
        };
        let bit = match k.VKey {
            VK_CONTROL | VK_LCONTROL | VK_RCONTROL => 1,
            VK_MENU | VK_LMENU | VK_RMENU => 2,
            VK_SHIFT | VK_LSHIFT | VK_RSHIFT => 4,
            _ => 0,
        };
        if key.includes(bit) {
            if down {
                self.held |= bit;
            } else if up && self.held & bit != 0 {
                self.held &= !bit;
                let stop = !self.matched;
                if self.held == 0 {
                    self.matched = false;
                }
                return stop;
            }
            return false;
        }
        if down && key.matches(k.VKey, self.held) {
            self.matched = true;
            return false;
        }
        down
    }
}
impl Drop for StopKeys {
    fn drop(&mut self) {
        self.failed = false;
        self.arm(null_mut(), false);
    }
}

#[test]
fn physical_key_stops_but_macro_input_and_key_release_do_not() {
    for vk in [0x41, 0x57, 0x20, 0x77, 0x1b, 0x10, 0xa0, 0xa1] {
        let mut key = RAWKEYBOARD {
            Message: WM_KEYDOWN,
            VKey: vk,
            ..Default::default()
        };
        assert!(ReplayChord::default().stop(key, None));
        let default = crate::eat::Config::default().stop_key;
        assert_eq!(
            ReplayChord::default().filtered(key, None, default),
            matches!(vk, 0x20 | 27)
        );
        assert_eq!(
            ReplayChord::default().filtered(key, None, Some(0x77)),
            matches!(vk, 0x77 | 27)
        );
        key.ExtraInformation = crate::eat::windows::MACRO_INPUT as u32;
        assert!(!ReplayChord::default().stop(key, None));
        assert!(!ReplayChord::default().filtered(key, None, default));
        key.Message = WM_KEYUP;
        key.ExtraInformation = 0;
        assert!(!ReplayChord::default().stop(key, None));
    }
}

#[test]
fn only_a_complete_recorder_chord_is_exempt() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    let mut state = ReplayChord::default();
    let mut press = |vk, msg, key| {
        state.stop(
            RAWKEYBOARD {
                Message: msg,
                VKey: vk,
                ..Default::default()
            },
            key,
        )
    };
    let record = replay::Shortcut::checked(VK_F10, 2);
    assert!(!press(VK_LMENU, WM_SYSKEYDOWN, record));
    assert!(!press(VK_F10, WM_SYSKEYDOWN, record));
    assert!(!press(VK_F10, WM_SYSKEYUP, record));
    assert!(!press(VK_LMENU, WM_KEYUP, record));
    assert!(press(VK_F10, WM_KEYDOWN, record));
    assert!(!press(VK_MENU, WM_SYSKEYDOWN, record));
    assert!(press(VK_MENU, WM_SYSKEYUP, record));
    assert!(!press(
        VK_F8,
        WM_KEYDOWN,
        replay::Shortcut::checked(VK_F8, 0)
    ));
    assert!(press(VK_F8, WM_KEYDOWN, None));
}
