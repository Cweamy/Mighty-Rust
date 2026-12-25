//! Signed offers only. Downloading and replacing the running copy each
//! require a separate user action. Closing never starts an install.
mod crypto;
mod storage;
#[cfg(test)]
mod tests;
mod transport;

type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "Invalid release details. Update skipped.";

fn version(value: &str) -> Result<[u32; 3]> {
    let mut parts = value.split('.');
    let mut numbers = [0; 3];
    for n in &mut numbers {
        let part = parts.next().ok_or(INVALID)?;
        *n = part.parse().map_err(|_| INVALID)?;
        if part != n.to_string() {
            return Err(INVALID);
        }
    }
    if parts.next().is_some() {
        return Err(INVALID);
    }
    Ok(numbers)
}

fn newer(body: &[u8], current: &str) -> Result<Option<String>> {
    let json: serde_json::Value = serde_json::from_slice(body).map_err(|_| INVALID)?;
    if json["draft"] != false || json["prerelease"] != false {
        return Err(INVALID);
    }
    let tag = json["tag_name"].as_str().ok_or(INVALID)?;
    let next = version(tag.strip_prefix('v').ok_or(INVALID)?)?;
    Ok((next > version(current)?).then(|| tag.to_owned()))
}

const LATEST_URL: &str = "https://api.github.com/repos/Cweamy/Mighty-Rust/releases/latest";
const REPO: &str = "Cweamy/Mighty-Rust";
const ASSET: &str = "mighty-rust.exe";
const MAX_BYTES: usize = 64 * 1024 * 1024;
const CURRENT: &str = env!("CARGO_PKG_VERSION");

struct Offer {
    tag: String,
    notes: String,
    size: usize,
    hash: [u8; 32],
}

impl Offer {
    fn verify(&self, bytes: &[u8]) -> Result<()> {
        if bytes.len() != self.size || crypto::digest(bytes)? != self.hash {
            return Err("File size or signature mismatch. Update skipped.");
        }
        Ok(())
    }
}

fn authenticate(
    current: &str,
    pin: &crypto::Public,
    tag: &str,
    body: &[u8],
    sig: &[u8],
) -> Result<Offer> {
    crypto::verify(pin, body, sig)?;
    let text = std::str::from_utf8(body).map_err(|_| INVALID)?;
    let mut lines = text.split_terminator('\n');
    for expected in [
        "mighty-update-v1",
        REPO,
        "stable",
        "windows-x86_64",
        tag,
        ASSET,
    ] {
        if lines.next() != Some(expected) {
            return Err(INVALID);
        }
    }
    if !cfg!(all(windows, target_arch = "x86_64"))
        || version(tag.strip_prefix('v').ok_or(INVALID)?)? <= version(current)?
    {
        return Err(INVALID);
    }
    let raw = lines.next().ok_or(INVALID)?;
    let size: usize = raw.parse().map_err(|_| INVALID)?;
    let hex = lines.next().ok_or(INVALID)?;
    let notes = lines.next().ok_or(INVALID)?;
    if !text.ends_with('\n')
        || lines.next().is_some()
        || !(1..=MAX_BYTES).contains(&size)
        || size.to_string() != raw
        || hex.len() != 64
        || !hex
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        || notes.trim().is_empty()
        || notes.ends_with(' ')
        || notes.len() > 42
        || !notes.bytes().all(|c| (32..=126).contains(&c))
    {
        return Err(INVALID);
    }
    let mut hash = [0; 32];
    for (i, b) in hash.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|_| INVALID)?;
    }
    Ok(Offer {
        tag: tag.to_owned(),
        notes: notes.to_owned(),
        size,
        hash,
    })
}

// Bootstrap only through a separately reviewed, trusted build. No runtime override.
const PIN: Option<crypto::Public> = Some([
    69, 67, 83, 49, 32, 0, 0, 0, 193, 101, 217, 128, 193, 225, 10, 87, 206, 84, 66, 4, 153, 173, 0,
    34, 214, 160, 223, 137, 81, 38, 59, 160, 209, 15, 62, 72, 159, 38, 62, 17, 72, 238, 120, 208,
    171, 111, 6, 247, 91, 90, 10, 63, 120, 195, 89, 154, 66, 31, 90, 35, 242, 78, 128, 111, 29,
    120, 226, 196, 9, 136, 9, 50,
]);
const NO_KEY: &str = "Downloads require a trusted signing key.";
enum Job {
    Startup,
    Load,
    Save(bool),
    Automatic,
    Check,
    Download(Offer),
}
struct Package {
    offer: Offer,
    bytes: Vec<u8>,
}
enum Reply {
    Current,
    Notice(String),
    Prompt(Offer),
    Preference(bool),
    PreferenceUnavailable(&'static str),
    Ready(String, Offer),
}

fn execute(
    current: &str,
    pin: Option<&crypto::Public>,
    job: Job,
    mut get: impl FnMut(&str, usize) -> Result<Vec<u8>>,
    store: impl Fn() -> Result<storage::Store>,
    cancel: &Cancel,
) -> Result<Reply> {
    cancel.active()?;
    let asset =
        |tag: &str, name: &str| format!("https://github.com/{REPO}/releases/download/{tag}/{name}");
    match job {
        Job::Startup => Ok(Reply::Preference(store()?.initial(cancel)?)),
        Job::Load => Ok(Reply::Preference(store()?.automatic()?)),
        Job::Save(on) => {
            store()?.set_automatic(on, cancel)?;
            Ok(Reply::Preference(on))
        }
        Job::Check | Job::Automatic => {
            // Another session may have opted out since our previous poll.
            if matches!(job, Job::Automatic) {
                match store().and_then(storage::Store::automatic) {
                    Ok(true) => (),
                    Ok(false) => return Ok(Reply::Preference(false)),
                    Err(msg) => return Ok(Reply::PreferenceUnavailable(msg)),
                }
            }
            cancel.active()?;
            let latest = get(LATEST_URL, 256 * 1024)?;
            cancel.active()?;
            let Some(tag) = newer(&latest, current)? else {
                return Ok(Reply::Current);
            };
            // Metadata never supplies a download location, notes or trust.
            // A verification failure below must not fall back to this branch.
            let Some(key) = pin else {
                return Ok(Reply::Notice(tag));
            };
            let body = get(&asset(&tag, "mighty-update.txt"), 512)?;
            cancel.active()?;
            let sig = get(&asset(&tag, "mighty-update.sig"), 64)?;
            cancel.active()?;
            Ok(Reply::Prompt(authenticate(
                current, key, &tag, &body, &sig,
            )?))
        }
        Job::Download(offer) => {
            if pin.is_none() {
                return Err(NO_KEY);
            }
            // A prompt can be left open across releases. Require fresh consent
            // if the latest stable tag changed in either direction.
            if version(offer.tag.strip_prefix('v').ok_or(INVALID)?)? <= version(current)?
                || newer(&get(LATEST_URL, 256 * 1024)?, current)?.as_deref() != Some(&offer.tag)
            {
                return Err("Release changed. Check again.");
            }
            cancel.active()?;
            let bytes = get(&asset(&offer.tag, ASSET), offer.size)?;
            offer.verify(&bytes)?;
            cancel.active()?;
            let package = Package { offer, bytes };
            let folder = store()?.stage(
                &package,
                cancel,
                #[cfg(test)]
                || {},
            )?;
            Ok(Reply::Ready(folder, package.offer))
        }
    }
}

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Default)]
struct Cancel(AtomicU8);
impl Cancel {
    const ACTIVE: u8 = 0;
    const STOPPED: u8 = 1;
    const PUBLISHING: u8 = 2;
    fn active(&self) -> Result<()> {
        if self.0.load(Ordering::Acquire) == Self::ACTIVE {
            Ok(())
        } else {
            Err("Cancelled.")
        }
    }
    fn stop(&self) -> bool {
        self.0
            .compare_exchange(
                Self::ACTIVE,
                Self::STOPPED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }
    // Final publication and cancellation have one winner. Never block the UI on disk I/O.
    fn commit(&self) -> Result<()> {
        self.0
            .compare_exchange(
                Self::ACTIVE,
                Self::PUBLISHING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map(|_| ())
            .map_err(|_| "Cancelled.")
    }
}

use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Command {
    Check,
    Background,
    RetryPreference,
    Accept,
    Install,
    Later,
}

enum Phase {
    Disabled,
    Idle(&'static str),
    Preference,
    Checking,
    Notice(String),
    Prompt(Offer),
    Downloading,
    Cancelling,
    Ready(String, Offer),
}

fn eligible(package: &str, testing: bool, has_args: bool, preview: bool) -> bool {
    cfg!(all(windows, target_arch = "x86_64"))
        && package == "mighty-rust"
        && !testing
        && !has_args
        && !preview
}

fn allowed() -> bool {
    eligible(
        env!("CARGO_PKG_NAME"),
        cfg!(test),
        std::env::args_os().len() != 1,
        std::env::var_os("LIFT_UI_PREVIEW").is_some()
            || std::env::var_os("SETTINGS_PREVIEW").is_some(),
    )
}

pub(super) struct Session {
    phase: Phase,
    // None means unread, interrupted or failed. Only a known choice can be toggled.
    background: Option<bool>,
    next: Option<Instant>,
    worker: Option<JoinHandle<Result<Reply>>>,
    cancel: Arc<Cancel>,
}

// Constructors used for previews, tests and dry runs never start a worker.
impl Default for Session {
    fn default() -> Self {
        Self {
            phase: Phase::Disabled,
            background: None,
            next: None,
            worker: None,
            cancel: Arc::default(),
        }
    }
}

impl Session {
    pub(super) fn live() -> Self {
        if !allowed() {
            return Self::default();
        }
        let mut s = Self::loading();
        s.start(Job::Startup);
        s
    }

    fn loading() -> Self {
        let mut s = Self::default();
        s.phase = Phase::Preference;
        s
    }

    #[cfg(test)]
    pub(super) fn fixture() -> Self {
        let mut s = Self::loading();
        s.complete(Ok(Reply::Preference(false)), Instant::now());
        s
    }

    pub(super) fn enabled(&self) -> bool {
        !matches!(self.phase, Phase::Disabled)
    }
    pub(super) fn background(&self) -> Option<bool> {
        self.background
    }
    pub(super) fn status(&self) -> &'static str {
        match self.phase {
            Phase::Disabled => "Updates unavailable in this build.",
            Phase::Idle(msg) => msg,
            Phase::Preference => "Reading or saving update settings...",
            Phase::Checking => "Checking for a stable release...",
            Phase::Notice(_) => "Newer version listed on GitHub.",
            Phase::Prompt(_) => "A signed update is available.",
            Phase::Downloading => "Downloading and verifying...",
            Phase::Cancelling => "Cancelling...",
            Phase::Ready(..) => "Verified and ready to install.",
        }
    }
    pub(super) fn notice(&self) -> Option<&str> {
        if let Phase::Notice(tag) = &self.phase {
            Some(tag)
        } else {
            None
        }
    }
    pub(super) fn has_update(&self) -> bool {
        matches!(self.phase, Phase::Prompt(_) | Phase::Notice(_))
    }
    pub(super) fn prompt(&self) -> Option<(&str, &str)> {
        if let Phase::Prompt(o) = &self.phase {
            Some((&o.tag, &o.notes))
        } else {
            None
        }
    }
    pub(super) fn folder(&self) -> Option<&str> {
        if let Phase::Ready(folder, _) = &self.phase {
            Some(folder)
        } else {
            None
        }
    }
    pub(super) fn ready_version(&self) -> Option<&str> {
        if let Phase::Ready(_, offer) = &self.phase {
            Some(&offer.tag)
        } else {
            None
        }
    }
    pub(super) fn install(&mut self) -> Option<storage::Restart> {
        let Phase::Ready(folder, offer) = &self.phase else {
            return None;
        };
        let result = storage::Store::local().and_then(|store| store.install(folder, offer));
        match result {
            Ok(restart) => Some(restart),
            Err(reason) => {
                self.phase = Phase::Idle(reason);
                None
            }
        }
    }
    pub(super) fn can_check(&self) -> bool {
        matches!(self.phase, Phase::Idle(_))
    }
    pub(super) fn cancellable(&self) -> bool {
        matches!(self.phase, Phase::Checking | Phase::Downloading)
    }

    fn due(&mut self, now: Instant) -> Option<Job> {
        if self.background == Some(true) && self.next.is_some_and(|t| now >= t) && self.can_check()
        {
            self.request(Command::Check, now)?;
            return Some(Job::Automatic);
        }
        None
    }

    fn request(&mut self, cmd: Command, now: Instant) -> Option<Job> {
        let job = match cmd {
            Command::Background if self.can_check() => {
                let on = self.background.take()?;
                self.next = None;
                self.phase = Phase::Preference;
                Job::Save(!on)
            }
            Command::RetryPreference if self.can_check() && self.background.is_none() => {
                self.phase = Phase::Preference;
                Job::Load
            }
            Command::Check if self.can_check() => {
                self.next =
                    (self.background == Some(true)).then(|| now + Duration::from_secs(86400));
                self.phase = Phase::Checking;
                Job::Check
            }
            Command::Accept if self.prompt().is_some() => {
                let Phase::Prompt(offer) = std::mem::replace(&mut self.phase, Phase::Downloading)
                else {
                    unreachable!()
                };
                Job::Download(offer)
            }
            Command::Later => {
                if self.cancellable() && self.cancel.stop() {
                    self.phase = Phase::Cancelling;
                } else if self.has_update() || self.folder().is_some() {
                    self.phase = Phase::Idle("Check for a stable release.");
                }
                return None;
            }
            _ => return None,
        };
        self.cancel = Arc::default();
        Some(job)
    }

    fn complete(&mut self, result: Result<Reply>, now: Instant) {
        self.phase = match (&self.phase, result) {
            (Phase::Cancelling, _) => Phase::Idle("Cancelled."),
            (_, Err(msg)) => Phase::Idle(msg),
            (Phase::Checking, Ok(Reply::PreferenceUnavailable(msg))) => {
                self.background = None;
                self.next = None;
                Phase::Idle(msg)
            }
            (Phase::Checking, Ok(Reply::Preference(false))) => {
                self.background = Some(false);
                self.next = None;
                Phase::Idle("Check for a stable release.")
            }
            (Phase::Preference, Ok(Reply::Preference(on))) => {
                self.background = Some(on);
                self.next = on.then_some(now);
                Phase::Idle("Check for a stable release.")
            }
            (Phase::Checking, Ok(Reply::Current)) => Phase::Idle("No newer stable version found."),
            (Phase::Checking, Ok(Reply::Notice(tag))) => Phase::Notice(tag),
            (Phase::Checking, Ok(Reply::Prompt(o))) => Phase::Prompt(o),
            (Phase::Downloading, Ok(Reply::Ready(folder, offer))) => Phase::Ready(folder, offer),
            _ => Phase::Idle(INVALID),
        };
    }

    fn start(&mut self, job: Job) {
        if !allowed() {
            self.phase = Phase::Disabled;
            return;
        }
        let cancel = self.cancel.clone();
        match thread::Builder::new()
            .name("release-check".into())
            .spawn(move || {
                execute(
                    CURRENT,
                    PIN.as_ref(),
                    job,
                    |url, max| transport::get(url, max, &cancel),
                    storage::Store::local,
                    &cancel,
                )
            }) {
            Ok(worker) => self.worker = Some(worker),
            Err(_) => self.complete(Err("Cannot start the update worker."), Instant::now()),
        }
    }

    pub(super) fn act(&mut self, cmd: Command) {
        if let Some(job) = self.request(cmd, Instant::now()) {
            self.start(job)
        }
    }

    pub(super) fn poll(&mut self, close_held: bool) -> bool {
        if self.worker.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(worker) = self.worker.take()
        {
            self.complete(
                worker.join().unwrap_or(Err("Update worker stopped.")),
                Instant::now(),
            );
            return true;
        }
        if !close_held && let Some(job) = self.due(Instant::now()) {
            self.start(job);
            return true;
        }
        false
    }

    pub(super) fn close_pressed(&mut self) {
        if self.cancel.stop() && (self.cancellable() || matches!(self.phase, Phase::Preference)) {
            self.phase = Phase::Cancelling;
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.cancel.stop();
    }
}
