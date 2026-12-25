mod discord;
mod monitor;
pub(super) mod snapshot;
use std::{fs, path::PathBuf, ptr::null};
use windows_sys::Win32::{
    Foundation::{HWND, LocalFree},
    Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData},
    System::{
        DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard},
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
    },
};

pub const EVENTS: [&str; 8] = [
    "Training started",
    "Food eaten",
    "Out of food",
    "Auto Eat stopped",
    "Training stopped",
    "Under attack",
    "Combat log",
    "Roblox closed",
];

fn preferences(raw: &str) -> (u8, bool) {
    let mut words = raw.split_whitespace();
    match words.next() {
        Some("v2") => match (
            words.next().and_then(|v| v.parse::<u8>().ok()),
            words.next(),
            words.next(),
        ) {
            (Some(n), Some("on"), None) => (n, true),
            (Some(n), Some("off"), None) => (n, false),
            _ => (0, false),
        },
        // The first bit used to mean both start and stop. Delivery was disabled.
        Some(legacy) => {
            let old = legacy.parse::<u8>().unwrap_or(0) & 15;
            (old | ((old & 1) << 4), false)
        }
        _ => (0, false),
    }
}

pub struct Preferences {
    dir: PathBuf,
    pub alerts: bool,
    delivery: Option<std::thread::JoinHandle<Result<(), &'static str>>>,
    pending: u8,
    pending_mode: Option<usize>,
    pub minutes: u32,
    pub enabled: bool,
    pub editing: Option<String>,
    pub status: String,
    due: Option<std::time::Instant>,
    job: Option<std::thread::JoinHandle<Result<String, &'static str>>>,
    pub events: u8,
    pub saved: bool,
    pub message: &'static str,
}
impl Preferences {
    pub(super) fn sending(&self) -> bool {
        self.job.is_some() || self.delivery.is_some() || self.pending != 0
    }
    pub fn load(dir: PathBuf) -> Self {
        let (events, alerts) =
            preferences(&fs::read_to_string(dir.join("notifications.txt")).unwrap_or_default());
        let saved = dir.join("webhook.dpapi").exists();
        let raw = fs::read_to_string(dir.join("monitor.txt")).unwrap_or_default();
        let mut fields = raw.split_whitespace();
        let minutes = fields
            .next()
            .and_then(|s| s.parse().ok())
            .filter(|v| (1..=1440).contains(v))
            .unwrap_or(30);
        let enabled = saved && fields.next() == Some("on");
        Self {
            alerts: alerts && saved,
            delivery: None,
            pending: 0,
            pending_mode: None,
            minutes,
            enabled,
            editing: None,
            status: String::new(),
            due: None,
            job: None,
            dir,
            events,
            saved,
            message: "",
        }
    }
    fn save_choices(&mut self, events: u8, alerts: bool) -> bool {
        let state = if alerts { "on" } else { "off" };
        if fs::write(
            self.dir.join("notifications.txt"),
            format!("v2 {events} {state}"),
        )
        .is_err()
        {
            self.message = "Could not save preferences";
            return false;
        }
        self.events = events;
        self.alerts = alerts;
        self.pending &= if alerts { events } else { 0 };
        self.message = "";
        true
    }
    pub fn toggle(&mut self, i: usize) {
        if i < EVENTS.len() {
            self.save_choices(self.events ^ (1 << i), self.alerts);
        }
    }
    pub fn toggle_alerts(&mut self) {
        if !self.saved {
            self.message = "Paste a Discord webhook first";
            return;
        }
        self.save_choices(self.events, !self.alerts);
        if self.alerts && self.events == 0 {
            self.message = "Select the events to send below.";
        }
    }
    pub fn reset_interval(&mut self) {
        self.editing = None;
        self.minutes = 30;
        self.persist();
    }
    fn selected(&self, mask: u8) -> u8 {
        if self.alerts && self.saved {
            mask & self.events
        } else {
            0
        }
    }
    pub(super) fn notify(&mut self, mask: u8, mode: Option<usize>) {
        let next = self.selected(mask);
        if next == 0 {
            return;
        }
        if self.pending == 0 {
            self.pending_mode = mode;
        } else if self.pending_mode != mode {
            self.pending_mode = None;
        }
        self.pending |= next;
        self.start_delivery();
    }
    fn start_delivery(&mut self) {
        if self.pending == 0 || self.delivery.is_some() {
            return;
        }
        let mask = std::mem::take(&mut self.pending);
        let mode = self.pending_mode.take();
        let dir = self.dir.clone();
        // Never stall the input or render thread on a network round trip.
        self.delivery = std::thread::Builder::new()
            .name("event-alert".into())
            .spawn(move || discord::events(&dir, mask, mode))
            .ok();
        if self.delivery.is_none() {
            self.message = "Could not start Discord delivery";
        }
    }
    fn poll_delivery(&mut self, finish: bool) -> bool {
        if !self
            .delivery
            .as_ref()
            .is_some_and(|h| finish || h.is_finished())
        {
            return false;
        }
        if let Err(message) = self
            .delivery
            .take()
            .unwrap()
            .join()
            .unwrap_or(Err("Alert failed"))
        {
            self.message = message;
        }
        self.start_delivery();
        true
    }
    pub(super) fn finish_delivery(&mut self) {
        while self.poll_delivery(true) {}
    }
    pub fn clear(&mut self) {
        if self.sending() {
            self.message = "Wait for delivery to finish";
            return;
        }
        if !self.save_choices(self.events, false) {
            return;
        }
        if fs::remove_file(self.dir.join("webhook.dpapi")).is_ok() {
            self.saved = false;
            self.enabled = false;
            self.persist();
            self.message = "Webhook removed";
        } else {
            self.message = "Could not remove webhook";
        }
    }
    pub fn paste(&mut self, hwnd: HWND) {
        if self.sending() {
            self.message = "Wait for delivery to finish";
            return;
        }
        let Some(url) = clipboard_url(hwnd) else {
            self.message = "Copy a Discord webhook URL first";
            return;
        };
        let Some(blob) = protect(url.as_bytes()) else {
            self.message = "Could not protect webhook";
            return;
        };
        if !self.save_choices(self.events, false) {
            return;
        }
        let tmp = self.dir.join("webhook.tmp");
        if fs::write(&tmp, blob)
            .and_then(|_| fs::rename(tmp, self.dir.join("webhook.dpapi")))
            .is_ok()
        {
            self.saved = true;
            self.enabled = false;
            self.persist();
            self.message = "Webhook saved locally";
        } else {
            self.message = "Could not save webhook";
        }
    }
}
fn valid(url: &str) -> bool {
    discord::webhook(url).is_some()
}
fn clipboard_url(hwnd: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return None;
        }
        let handle = GetClipboardData(13); // CF_UNICODETEXT
        let mut url = None;
        if !handle.is_null() {
            let ptr = GlobalLock(handle);
            if !ptr.is_null() {
                let data = std::slice::from_raw_parts(
                    ptr.cast::<u16>(),
                    (GlobalSize(handle) / 2).min(4097),
                );
                if let Some(end) = data.iter().position(|&ch| ch == 0) {
                    url = String::from_utf16(&data[..end])
                        .ok()
                        .map(|s| s.trim().to_owned())
                        .filter(|s| valid(s));
                }
                GlobalUnlock(handle);
            }
        }
        CloseClipboard();
        url
    }
}
fn protect(bytes: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: bytes.len() as u32,
            pbData: bytes.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        if CryptProtectData(
            &input,
            null(),
            null(),
            null(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        ) == 0
        {
            return None;
        }
        let data = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Some(data)
    }
}

#[test]
fn local_preferences() {
    assert!(!valid("http://example.org/hook"));
    assert!(!valid("https://example.org/"));
    assert!(!valid("https://example.org/hook"));
    let dir = std::env::temp_dir().join(format!("mighty-rust-prefs-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut prefs = Preferences::load(dir.clone());
    prefs.toggle(1);
    assert_eq!(Preferences::load(dir.clone()).events, 2);
    fs::remove_file(dir.join("notifications.txt")).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn upgrade_does_not_enable_sending() {
    assert_eq!(preferences("15"), (31, false));
    assert_eq!(preferences("1"), (17, false));
    assert_eq!(preferences("v2 128 on"), (128, true));
    assert_eq!(preferences("v2 128 oops"), (0, false));
    assert_eq!(preferences("v2 300 on"), (0, false));
    let dir = std::env::temp_dir().join(format!("mighty-rust-alerts-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("notifications.txt"), "1").unwrap();
    let mut prefs = Preferences::load(dir.clone());
    assert_eq!(prefs.selected(u8::MAX), 0);
    prefs.toggle_alerts();
    assert!(!prefs.alerts);
    prefs.saved = true;
    prefs.toggle(6);
    prefs.toggle(8);
    assert_eq!(prefs.selected(u8::MAX), 0);
    prefs.toggle_alerts();
    assert_eq!(prefs.selected(u8::MAX), 17 | 64);
    assert_eq!(prefs.selected(2), 0);
    let no_webhook = Preferences::load(dir.clone());
    assert!(!no_webhook.alerts);
    assert_eq!(no_webhook.events, 81);
    assert!(!prefs.sending());
    fs::remove_file(dir.join("notifications.txt")).unwrap();
    fs::remove_dir(dir).unwrap();
}
