use super::*;
use crate::eat::windows::capture;
use std::time::{Duration, Instant};

impl Preferences {
    pub(super) fn persist(&mut self) {
        self.due = None;
        self.status.clear();
        self.message = "";
        let data = format!(
            "{} {}",
            self.minutes,
            if self.enabled { "on" } else { "off" }
        );
        if fs::write(self.dir.join("monitor.txt"), data).is_err() {
            self.message = "Monitor settings could not be saved";
        }
    }
    pub fn toggle_monitor(&mut self) {
        if !self.saved {
            self.message = "Paste a Discord webhook first";
            return;
        }
        self.enabled = !self.enabled;
        self.persist();
    }
    pub fn commit(&mut self) -> bool {
        let Some(raw) = self.editing.take() else {
            return true;
        };
        if raw.is_empty() {
            return true;
        }
        let Some(n) = raw.parse::<u32>().ok().filter(|n| (1..=1440).contains(n)) else {
            self.message = "Enter 1–1440 minutes";
            return false;
        };
        self.minutes = n;
        self.persist();
        true
    }
    pub fn key(&mut self, key: u16) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let Some(raw) = &mut self.editing else {
            return;
        };
        match key {
            VK_ESCAPE => self.editing = None,
            VK_RETURN | VK_TAB => {
                self.commit();
            }
            VK_BACK => {
                raw.pop();
            }
            0x30..=0x39 | VK_NUMPAD0..=VK_NUMPAD9 if raw.len() < 4 => {
                raw.push((b'0' + (key % 16) as u8) as char)
            }
            _ => {}
        }
    }
    pub fn launch(&mut self, game: HWND, preview: bool) {
        if self.job.is_some() {
            return;
        }
        if !preview && !self.saved {
            self.message = "Paste a Discord webhook first";
            return;
        }
        self.message = "";
        self.status = if preview {
            "Preparing local preview…"
        } else {
            "Updating Discord…"
        }
        .into();
        let dir = self.dir.clone();
        let handle = game as usize;
        if !preview {
            self.due = None;
        }
        self.job = Some(std::thread::spawn(move || {
            unsafe {
                use windows_sys::Win32::UI::HiDpi::*;
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }
            let game = handle as HWND;
            if !crate::is_player(game) {
                return Err("Roblox unavailable");
            }
            let frame = capture(game).ok_or("Restore the 800 × 599 Roblox window")?;
            if frame.0.iter().all(|p| p & 0xffffff == 0) {
                return Err("Blank capture. Restore Roblox.");
            }
            let shot = snapshot::make(frame)?;
            let result = if preview {
                let folder = dir.join("Monitor");
                fs::create_dir_all(&folder).map_err(|_| "Cannot create preview folder")?;
                for (name, bytes) in [("fatigue.png", &shot.crop), ("roblox.png", &shot.game)] {
                    fs::write(folder.join(name), bytes).map_err(|_| "Could not save preview")?;
                }
                use std::os::windows::process::CommandExt;
                let _ = std::process::Command::new("explorer.exe")
                    .arg(&folder)
                    .creation_flags(0x08000000)
                    .spawn();
                "Local preview saved"
            } else {
                discord::publish(&dir, &shot)?
            };
            let reading = shot.reading.as_deref().unwrap_or("unreadable");
            Ok(format!("{result} · Fatigue {reading}"))
        }));
    }
    fn schedule(&mut self, now: Instant, farming: bool) -> bool {
        if !self.enabled || !farming {
            self.due = None;
            return false;
        }
        let interval = Duration::from_secs(60 * u64::from(self.minutes));
        let due = self.due.get_or_insert(now + interval);
        if now < *due || self.job.is_some() {
            return false;
        }
        *due = now + interval;
        true
    }
    pub fn poll(&mut self, game: HWND, farming: bool) -> bool {
        let mut changed = self.poll_delivery(false);
        if self.job.as_ref().is_some_and(|j| j.is_finished()) {
            let result = self
                .job
                .take()
                .unwrap()
                .join()
                .unwrap_or(Err("Monitor failed"));
            self.status = result.unwrap_or_else(str::to_owned);
            self.message = "";
            use std::io::Write;
            if let Ok(mut log) = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.dir.join("monitor.log"))
            {
                let mut t = windows_sys::Win32::Foundation::SYSTEMTIME::default();
                unsafe {
                    windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
                }
                let _ = writeln!(
                    log,
                    "{:04}-{:02}-{:02} {:02}:{:02}:{:02}  {}",
                    t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, self.status
                );
            }
            changed = true;
        }
        if self.schedule(Instant::now(), farming) {
            self.launch(game, false);
            changed = true;
        }
        changed
    }
}

#[test]
fn schedule_runs_only_during_farming() {
    let mut p = Preferences::load(PathBuf::new());
    let t = Instant::now();
    assert_eq!(p.minutes, 30);
    p.enabled = true;
    assert!(!p.schedule(t, false));
    assert!(!p.schedule(t, true));
    assert!(!p.schedule(t + Duration::from_secs(1799), true));
    assert!(p.schedule(t + Duration::from_secs(1800), true));
    assert!(!p.schedule(t + Duration::from_secs(1801), true));
    assert!(!p.schedule(t + Duration::from_secs(3600), false));
    assert!(!p.schedule(t + Duration::from_secs(3620), true));
}
