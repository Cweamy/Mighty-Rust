//! Optional, recorder-owned instant replay. No NVIDIA APIs or video uploads.
use super::*;
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Trigger {
    #[default]
    Off,
    Attack,
    CombatLog,
    Stop,
}
impl Trigger {
    pub const OPTIONS: [(Self, &'static str); 4] = [
        (Self::Off, "Off"),
        (Self::Attack, "Attack"),
        (Self::CombatLog, "Combat log"),
        (Self::Stop, "Macro stop"),
    ];
    fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Attack => "attack",
            Self::CombatLog => "log",
            Self::Stop => "stop",
        }
    }
}

const MODS: [(u16, &str); 3] = [(VK_CONTROL, "Ctrl"), (VK_MENU, "Alt"), (VK_SHIFT, "Shift")];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Shortcut {
    key: u16,
    mods: u8,
}

fn down(key: u16) -> bool {
    unsafe { GetAsyncKeyState(i32::from(key)) < 0 }
}

impl Shortcut {
    pub(super) fn checked(key: u16, mods: u8) -> Option<Self> {
        // Keep shortcuts separate from ordinary movement and text input.
        let function = (VK_F1..=VK_F24).contains(&key);
        let modified = mods & 3 != 0 && matches!(key,0x30..=0x39|0x41..=0x5a);
        if mods > 7
            || !(function || modified)
            || (mods & 2 != 0 && key == VK_F4)
            || (mods & 1 != 0 && key == VK_W)
        {
            return None;
        }
        Some(Self { key, mods })
    }
    pub fn label(self) -> String {
        let mut name = String::new();
        for (i, (_, s)) in MODS.iter().enumerate() {
            if self.mods & (1 << i) != 0 {
                name.push_str(s);
                name.push('+');
            }
        }
        if (VK_F1..=VK_F24).contains(&self.key) {
            name.push_str(&format!("F{}", self.key - VK_F1 + 1));
        } else {
            name.push(self.key as u8 as char);
        }
        name
    }
    pub(super) fn matches(self, key: u16, held: u8) -> bool {
        self.key == key && self.mods == held
    }
    pub(super) fn includes(self, bit: u8) -> bool {
        self.mods & bit != 0
    }
    fn keys(self) -> Vec<u16> {
        let mut keys = Vec::with_capacity(4);
        for (i, (vk, _)) in MODS.into_iter().enumerate() {
            if self.mods & (1 << i) != 0 {
                keys.push(vk);
            }
        }
        keys.push(self.key);
        keys
    }
    fn inputs(self) -> Vec<INPUT> {
        let keys = self.keys();
        let event = |vk, up| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: unsafe { MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC) as u16 },
                    dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                    dwExtraInfo: crate::eat::windows::MACRO_INPUT,
                    ..Default::default()
                },
            },
        };
        keys.iter()
            .map(|&k| event(k, false))
            .chain(keys.iter().rev().map(|&k| event(k, true)))
            .collect()
    }
    fn send(self, game: HWND) -> bool {
        if game.is_null()
            || !is_player(game)
            || unsafe { GetForegroundWindow() != game }
            || [VK_LWIN, VK_RWIN, VK_MENU, VK_SHIFT, VK_CONTROL, self.key]
                .into_iter()
                .any(down)
        {
            return false;
        }
        let events = self.inputs();
        let size = size_of::<INPUT>() as i32;
        let n = unsafe { SendInput(events.len() as u32, events.as_ptr(), size) } as usize;
        if n == events.len() {
            return true;
        }
        // On partial injection release just the keys this batch still owns.
        let held = n.min(events.len() - n);
        if held > 0 {
            let tail = &events[events.len() - held..];
            unsafe {
                SendInput(held as u32, tail.as_ptr(), size);
            }
        }
        false
    }
}
fn modifiers() -> u8 {
    MODS.iter()
        .enumerate()
        .fold(0, |mask, (i, (key, _))| mask | (u8::from(down(*key)) << i))
}

#[derive(Default)]
pub(super) struct Replay {
    pub trigger: Trigger,
    pub key: Option<Shortcut>,
    pub binding: bool,
    pending: Option<Trigger>,
    pub message: &'static str,
    file: PathBuf,
    last: Option<Instant>,
}
impl Replay {
    pub fn load(dir: &std::path::Path) -> Self {
        let file = dir.join("instant-replay.txt");
        let mut replay = Self {
            file,
            ..Self::default()
        };
        if let Ok(data) = fs::read_to_string(&replay.file) {
            let mut words = data.split_whitespace();
            let trigger = words.next();
            replay.key = words
                .next()
                .and_then(|s| s.parse().ok())
                .zip(words.next().and_then(|s| s.parse().ok()))
                .and_then(|(key, mods)| Shortcut::checked(key, mods));
            if replay.key.is_some() {
                replay.trigger = Trigger::OPTIONS
                    .into_iter()
                    .find(|(kind, _)| Some(kind.id()) == trigger)
                    .map(|a| a.0)
                    .unwrap_or_default();
            }
        }
        replay
    }
    fn save(&mut self) {
        let data = self.key.map_or_else(
            || "off".into(),
            |s| format!("{} {} {}", self.trigger.id(), s.key, s.mods),
        );
        self.message = if fs::write(&self.file, data).is_ok() {
            ""
        } else {
            "Could not save replay settings"
        };
    }
    pub fn cancel_binding(&mut self) {
        if self.binding {
            self.message = "";
        }
        self.binding = false;
        self.pending = None;
    }
    pub fn clear(&mut self) {
        self.key = None;
        self.trigger = Trigger::Off;
        self.cancel_binding();
        self.save();
    }
    pub fn choose(&mut self, trigger: Trigger) {
        if trigger != Trigger::Off && self.key.is_none() {
            self.message = "Press your recorder shortcut. Esc cancels.";
            self.pending = Some(trigger);
            self.binding = true;
            return;
        }
        self.cancel_binding();
        self.trigger = trigger;
        self.save();
    }
    pub fn bind(&mut self, key: u16) {
        self.bind_with(key, modifiers());
    }
    fn bind_with(&mut self, key: u16, mods: u8) {
        if key == VK_ESCAPE {
            self.cancel_binding();
            return;
        }
        if key == VK_BACK || key == VK_DELETE {
            self.clear();
            return;
        }
        if MODS.iter().any(|&(vk, _)| vk == key) {
            return;
        }
        if let Some(value) = Shortcut::checked(key, mods) {
            self.key = Some(value);
            if let Some(t) = self.pending.take() {
                self.trigger = t;
            }
            self.binding = false;
            self.save();
        } else {
            self.message = "Use a function key or Ctrl/Alt with a letter or number";
        }
    }
    pub fn fire(&mut self, game: HWND, trigger: Trigger) {
        if trigger != self.trigger || trigger == Trigger::Off {
            return;
        }
        let Some(key) = self.key else { return };
        if self
            .last
            .is_some_and(|t| t.elapsed() < Duration::from_secs(3))
        {
            return;
        }
        if key.send(game) {
            self.message = "Replay shortcut sent";
            self.last = Some(Instant::now());
        } else {
            self.message = "Shortcut skipped. Check focus and held keys.";
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts_are_optional_and_modifiers_release_in_reverse() {
        assert_eq!(Replay::default().key, None);
        assert_eq!(Replay::default().trigger, Trigger::Off);
        for (key, mods, expected) in [
            (VK_F8, 0, "F8"),
            (VK_F10, 2, "Alt+F10"),
            (VK_F12, 5, "Ctrl+Shift+F12"),
            (VK_R, 3, "Ctrl+Alt+R"),
        ] {
            let s = Shortcut::checked(key, mods).unwrap();
            assert_eq!(s.label(), expected);
            let inputs = s.inputs();
            for i in 0..inputs.len() / 2 {
                let (press, up) = unsafe {
                    (
                        inputs[i].Anonymous.ki,
                        inputs[inputs.len() - 1 - i].Anonymous.ki,
                    )
                };
                assert_eq!((press.wVk, press.dwFlags), (up.wVk, 0));
                assert_eq!(up.dwFlags, KEYEVENTF_KEYUP);
                assert_eq!(press.dwExtraInfo, crate::eat::windows::MACRO_INPUT);
            }
        }
        for (vk, mods) in [
            (VK_W, 0),
            (VK_ESCAPE, 0),
            (VK_F4, 2),
            (VK_W, 1),
            (VK_TAB, 2),
            (VK_F8, 8),
        ] {
            assert_eq!(Shortcut::checked(vk, mods), None);
        }
    }
    #[test]
    fn unbound_and_invalid_shortcuts_never_arm_the_recorder() {
        let dir = std::env::temp_dir().join(format!("mighty-rust-replay-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut r = Replay::load(&dir);
        r.choose(Trigger::Attack);
        assert!(r.binding && r.trigger == Trigger::Off);
        r.bind_with(VK_ESCAPE, 0);
        assert!(!r.binding && r.key.is_none());
        r.choose(Trigger::Stop);
        r.bind_with(VK_MENU, 2);
        r.bind_with(VK_F10, 2);
        let check = Replay::load(&dir);
        assert_eq!(check.key.unwrap().label(), "Alt+F10");
        assert_eq!(check.trigger, Trigger::Stop);
        r.bind_with(VK_F8, 0);
        r.choose(Trigger::CombatLog);
        let saved = Replay::load(&dir);
        assert_eq!(saved.trigger, Trigger::CombatLog);
        assert!(saved.key.is_some());
        r.clear();
        assert_eq!(Replay::load(&dir).key, None);
        fs::write(&r.file, "log 87 0").unwrap();
        assert_eq!(Replay::load(&dir).trigger, Trigger::Off);
        fs::remove_file(&r.file).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
