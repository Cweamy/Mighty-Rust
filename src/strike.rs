use crate::{
    HWND,
    eat::windows::{ready, send},
    recording::desktop::Stream,
};
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::POINT,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub const DEFAULT: u32 = 1000;
pub const DEFAULT_GAPS: [u64; 2] = [350, 975];
const M2_COOLDOWN: Duration = Duration::from_secs(4);
const BETWEEN_SETS_MS: u64 = 1500;
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Panel {
    Adjustment,
    Training,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    Tab(Panel),
    Adjust(i32),
    Edit(usize),
    Check,
    ConfirmM1(bool),
    Gap(usize, i32),
    Feature(usize),
    Auto,
    FatigueTest,
    HighTarget(bool),
    DisableLimit,
}

#[derive(Clone, Debug, PartialEq)]
struct Settings {
    delay: u32,
    // Retain the old manual sample when updating an existing settings file.
    start: u32,
    end: u32,
    reps: u32,
    sets: u32,
    gaps: [u64; 2],
    features: [bool; 2],
    high_target: bool,
    tracking: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            delay: DEFAULT,
            start: 0,
            end: 0,
            reps: 0,
            sets: 0,
            gaps: DEFAULT_GAPS,
            features: [true, false],
            high_target: false,
            tracking: true,
        }
    }
}
impl Settings {
    fn parse(data: &str) -> Option<Self> {
        let v = data
            .split_whitespace()
            .map(str::parse::<u32>)
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        let (values, tracking) = match v.as_slice() {
            [base @ .., enabled] if base.len() == 10 && *enabled <= 1 => (base, *enabled == 1),
            other => (other, true),
        };
        let (values, high_target) = match values {
            [base @ .., target] if base.len() == 9 && matches!(*target, 65 | 85) => {
                (base, *target == 85)
            }
            other => (other, false),
        };
        let (values, features) = match values {
            [base @ .., rhythm, scalar] if base.len() == 7 && *rhythm <= 1 && *scalar <= 1 => {
                (base, [*rhythm == 1, *scalar == 1])
            }
            other => (other, [false; 2]),
        };
        let gaps = match values {
            [_, _, _, _, _] => [250; 2],
            [_, _, _, _, _, a, b] if (50..=1500).contains(a) && (50..=1500).contains(b) => {
                [*a as u64, *b as u64]
            }
            _ => return None,
        };
        let [delay, start, end, reps, sets]: [u32; 5] = v[..5].try_into().ok()?;
        if !(600..=1500).contains(&delay) || end > 10000 || start > end || reps > 999999 {
            return None;
        }
        Some(Self {
            delay,
            start,
            end,
            reps,
            sets,
            gaps,
            features,
            high_target,
            tracking,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Phase {
    #[default]
    First,
    Heavy,
    Second,
}
impl Phase {
    fn target(self) -> usize {
        if self == Self::Heavy { 1 } else { 4 }
    }
}

// Confirm a fall across two samples. During a smooth drain, only a new
// sustained step after the debounce can start another punch.
#[derive(Default)]
struct Meter {
    last: u8,
    last_step: u8,
    last_ms: u32,
    initial: u8,
    low: u8,
    falls: Vec<u32>,
    candidate: Option<(u8, u32)>,
    locked: bool,
    stable: u8,
    drops: Vec<u32>,
}
impl Meter {
    fn start(px: u8) -> Self {
        Self {
            last: px,
            initial: px,
            low: px,
            ..Self::default()
        }
    }
    fn observe(&mut self, px: u8, ms: u32) {
        let step = self.last.saturating_sub(px);
        let confirmed = px.max(self.last);
        if confirmed < self.low {
            self.low = confirmed;
            self.falls.push(self.last_ms);
        }
        let since = ms.saturating_sub(self.drops.last().copied().unwrap_or(0));
        if self.locked && self.candidate.is_none() && self.stable >= 2 && since >= 100 {
            self.locked = false;
        }
        // A short plateau or a steep step over the previous slope can
        // separate overlapping hits. Don't infer a hit across a capture gap.
        if let Some((base, at)) = self.candidate.take() {
            if px < base {
                self.drops.push(at);
                self.locked = true;
                self.stable = u8::from(px >= self.last);
            }
        } else if self.locked
            && since >= 125
            && ms.saturating_sub(self.last_ms) <= 55
            && step >= self.last_step.saturating_add(2)
            && self.last_step <= 1
        {
            // Keep the lock if this was only a one-frame dip.
            self.stable = 0;
            self.candidate = Some((self.last - 1, ms));
        } else if self.locked {
            self.stable = if px >= self.last {
                self.stable.saturating_add(1)
            } else {
                0
            };
        } else if px < self.last {
            self.candidate = Some((self.last, ms));
        }
        self.last = px;
        self.last_step = step;
        self.last_ms = ms;
    }
    fn drain(&self) -> Option<(u8, u32)> {
        let amount = self.initial - self.low;
        let span = self.falls.last()? - self.falls.first()?;
        (amount >= 4 && span >= 300 && self.falls.len() >= 4).then_some((amount, span))
    }
}

// Time the first arrival at the lowest sustained stamina level. The interval
// between that arrival and regeneration is idle time, not part of the burst.
#[derive(Default)]
struct RecoveryCheck {
    initial: u8,
    low: u8,
    low_ms: u32,
    previous: (u8, u32),
    rise: Option<u32>,
    recovered: bool,
}
impl RecoveryCheck {
    fn start(px: u8) -> Self {
        Self {
            initial: px,
            low: px,
            previous: (px, 0),
            ..Self::default()
        }
    }
    fn observe(&mut self, px: u8, ms: u32) {
        if self.recovered {
            return;
        }
        let (prev, at) = self.previous;
        self.previous = (px, ms);
        // Reject a single bad low sample. With a descending bar, the higher
        // of the last two samples is the most recent confirmed low.
        let confirmed = px.max(prev);
        if confirmed < self.low {
            self.low = confirmed;
            self.low_ms = if prev >= px { at } else { ms };
        }
        if self.initial.saturating_sub(self.low) >= 3 && px >= self.low + 2 {
            if self.rise.is_some() && px >= prev {
                self.recovered = true;
            } else {
                self.rise = Some(ms);
            }
        } else {
            self.rise = None;
        }
    }
    fn suggested(&self) -> Option<u32> {
        self.recovered
            .then(|| self.low_ms.div_ceil(25).saturating_mul(25).clamp(600, 1500))
    }
}
#[derive(Default)]
struct Trial {
    previous_end: Option<Instant>,
    clicks: Vec<Instant>,
    gaps: [u64; 2],
}
impl Trial {
    fn transition(&mut self, index: usize, start: Instant, drop_ms: u32) -> bool {
        let Some(end) = self.previous_end else {
            return false;
        };
        let observed = start + Duration::from_millis(drop_ms as u64);
        // Only clicks before the first falling edge are candidates. Stamina
        // feedback includes game latency, so this estimates the gap, not hit confirmation.
        let Some(click) = self.clicks.iter().rev().find(|&&t| t <= observed) else {
            return false;
        };
        let gap = click.duration_since(end).as_millis() as u64;
        if gap > 1500 {
            return false;
        }
        self.gaps[index] = ((gap + 12) / 25 * 25).clamp(50, 1500);
        true
    }
}
// Rhythm is a floating meter. Its colored interior stays narrow and tall
// as the camera zooms, but the border, position and fill ratio can change.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Charge {
    Absent,
    Filling,
    Full,
}

fn rhythm_charge(frame: &crate::eat::vision::Frame) -> Charge {
    let color = |x, y| {
        let (r, g, b) = frame.rgb(x, y);
        if (r - 87).abs() <= 14
            && (g - 126).abs() <= 15
            && (b - 110).abs() <= 13
            && g > r + 18
            && g > b + 5
        {
            Charge::Filling
        } else if (r - 151).abs() <= 16
            && (g - 108).abs() <= 14
            && (b - 182).abs() <= 18
            && b > r + 14
            && r > g + 18
        {
            Charge::Full
        } else {
            Charge::Absent
        }
    };
    // Score the entire column, not just the lower (already purple) section.
    // Ignore short breaks at diagonal ticks. Prefer the longest visible run.
    let mut best = (0, 0);
    for x in (60..740).step_by(2) {
        let (mut hits, mut green, mut gap) = (0, 0, 0);
        for y in (155..584).step_by(3) {
            let c = color(x, y);
            if c != Charge::Absent
                && (color(x + 1, y) == c || color(x - 1, y) == c)
                && color(x - 22, y) == Charge::Absent
                && color(x + 22, y) == Charge::Absent
            {
                hits += 1;
                green += i32::from(c == Charge::Filling);
                gap = 0;
                if (hits, green) > best {
                    best = (hits, green);
                }
            } else {
                gap += 1;
                if gap >= 5 {
                    (hits, green) = (0, 0);
                }
            }
        }
    }
    match best {
        (0..=12, _) => Charge::Absent,
        (_, 0) => Charge::Full,
        _ => Charge::Filling,
    }
}

#[derive(Default)]
struct Rhythm {
    key: Option<crate::eat::windows::Pending>,
    missing: bool,
    waiting: Option<Instant>,
    tapped: Option<Instant>,
    full_seen: bool,
}
#[derive(Debug, PartialEq)]
enum RhythmAction {
    Tap,
    Wait,
    Ready,
    Timeout,
}
impl Rhythm {
    // Start Auto can tap R and send the first M1 on the same tick.
    fn tap_while_training(&mut self, charge: Charge, now: Instant) -> bool {
        if charge != Charge::Absent {
            self.tapped = None;
            return false;
        }
        if self.tapped.is_some() {
            return false;
        }
        self.tapped = Some(now);
        true
    }

    fn check(&mut self, charge: Charge, now: Instant, calibrate: bool) -> RhythmAction {
        use RhythmAction::*;
        if self
            .waiting
            .is_some_and(|t| now.duration_since(t) >= Duration::from_secs(15))
        {
            return Timeout;
        }
        if charge == Charge::Absent {
            self.full_seen = false;
            if self.waiting.is_none() {
                if !self.missing {
                    self.missing = true;
                    return Wait;
                }
                self.tapped = Some(now);
                self.waiting = Some(now);
                self.missing = false;
                return Tap;
            }
            return Wait;
        }
        self.missing = false;
        if self.waiting.is_none() && (!calibrate || charge == Charge::Full) {
            return Ready;
        }
        self.waiting.get_or_insert(now);
        if charge != Charge::Full {
            self.full_seen = false;
            return Wait;
        }
        let stable = self.full_seen;
        self.full_seen = true;
        if !stable
            || self
                .tapped
                .is_some_and(|t| now.duration_since(t) < Duration::from_secs(7))
        {
            return Wait;
        }
        self.waiting = None;
        self.tapped = None;
        self.full_seen = false;
        Ready
    }
}

pub(crate) fn percent(s: &str) -> Option<u32> {
    let x = s.parse::<f64>().ok()?;
    if !(0.0..=100.).contains(&x) || s.split_once('.').is_some_and(|(_, d)| d.len() > 2) {
        return None;
    }
    Some((x * 100.).round() as u32)
}
const TEST_SETS: u32 = 7;
const SPRINT_START_GRACE: Duration = Duration::from_secs(3);
const M1_CLICK_MS: u32 = 50;

#[derive(Default, PartialEq, Debug)]
enum RunStep {
    #[default]
    Start,
    Gap,
    Hold,
}
#[derive(Default)]
struct Warmup {
    step: RunStep,
    held: [bool; 2],
    progress: Option<(Instant, u8)>,
    percent: u16,
    retries: u32,
    target: u16,
}
impl Warmup {
    fn new(refills: u32) -> Self {
        let mut run = Self::default();
        run.target = if refills >= 2 { 50 } else { 70 };
        run
    }
    fn batch(
        &mut self,
        events: [(u16, bool); 2],
        send: &mut impl FnMut([(u16, bool); 2]) -> u32,
    ) -> Result<(), ()> {
        let sent = send(events);
        // Track partial sends so Drop releases only keys we actually pressed.
        for (key, down) in events.into_iter().take(sent as usize) {
            self.held[usize::from(key == VK_S)] = down;
        }
        (sent == 2).then_some(()).ok_or(())
    }
    fn release_keys(&mut self, send: &mut impl FnMut([(u16, bool); 2]) -> u32) -> Result<(), ()> {
        if self.held == [true, true] {
            self.batch([(VK_S, false), (VK_W, false)], send)?;
        }
        Ok(())
    }
    // Return the time to the next sample, or None when ready for the first M1.
    fn advance(
        &mut self,
        now: Instant,
        px: u8,
        mut send: impl FnMut([(u16, bool); 2]) -> u32,
    ) -> Result<Option<u64>, ()> {
        self.percent = px as u16 * 100 / 232;
        if px as u16 * 100 <= self.target * 232 {
            self.release_keys(&mut send)?;
            return Ok(None);
        }
        match self.step {
            RunStep::Start => {
                self.batch([(VK_W, true), (VK_W, false)], &mut send)?;
                self.step = RunStep::Gap;
                Ok(Some(100))
            }
            RunStep::Gap => {
                self.batch([(VK_S, true), (VK_W, true)], &mut send)?;
                self.step = RunStep::Hold;
                self.progress = Some((now, px));
                Ok(Some(100))
            }
            RunStep::Hold => {
                let (at, base) = self.progress.unwrap();
                if base.saturating_sub(px) >= 2 {
                    self.progress = Some((now, px));
                } else if now.duration_since(at) >= SPRINT_START_GRACE {
                    self.retries += 1;
                    self.step = RunStep::Start;
                    self.release_keys(&mut send)?;
                    return Ok(Some(200));
                }
                Ok(Some(100))
            }
        }
    }
}
impl Drop for Warmup {
    fn drop(&mut self) {
        for (i, key) in [(1, VK_S), (0, VK_W)] {
            if self.held[i] {
                crate::combat::movement_key(key, false);
            }
        }
    }
}

pub struct Strike {
    desktop: Stream,
    pub live: crate::overlay::fatigue::Live,
    pub bag: crate::overlay::fatigue::BagCheck,
    path: PathBuf,
    settings: Settings,
    pub panel: Panel,
    pub edit: Option<(usize, String)>,
    pub message: String,
    phase: Phase,
    rhythm: Rhythm,
    scalar: crate::eat::supplement::Batch,
    checking: bool,
    audio: Option<crate::punch_audio::Listener>,
    assisted: bool,
    suggestion: Option<u32>,
    started: Option<Instant>,
    pub clicks: u32,
    pub auto: bool,
    pub test_sets: Option<u32>,
    warmup: Option<Warmup>,
    refills: u32,
    full_sample: bool,
    resting: Option<u16>,
    unreadable_since: Option<Instant>,
    trial: Trial,
    retry: bool,
    default_trial: bool,
    pub confirm_m1: bool,
    confirmed_drain: Option<(u8, u32)>,
    m2_ready_at: Option<Instant>,

    burst_at: Instant,
    set_started: Option<Instant>,
    average_ms: Option<f64>,
    pub drops: usize,
    meter: Meter,
    recovery: RecoveryCheck,
    sample_at: Instant,
    next: Option<Instant>,
    release: Option<Instant>,
}
impl Strike {
    pub fn load(dir: PathBuf) -> Self {
        let path = dir.join("striking-power.txt");
        let settings = fs::read_to_string(&path)
            .ok()
            .and_then(|s| Settings::parse(&s))
            .unwrap_or_default();
        Self {
            desktop: Stream::default(),
            path,
            settings,
            live: Default::default(),
            bag: Default::default(),
            panel: Panel::Adjustment,
            edit: None,
            message: String::new(),
            phase: Phase::First,
            rhythm: Rhythm::default(),
            scalar: Default::default(),
            checking: false,
            audio: None,
            assisted: false,
            suggestion: None,
            started: None,
            clicks: 0,
            auto: false,
            test_sets: None,
            warmup: None,
            refills: 0,
            full_sample: false,
            resting: None,
            unreadable_since: None,
            trial: Trial::default(),
            retry: false,
            default_trial: false,
            confirm_m1: false,
            confirmed_drain: None,
            m2_ready_at: None,

            burst_at: Instant::now(),
            set_started: None,
            average_ms: None,
            drops: 0,
            meter: Meter::default(),
            recovery: RecoveryCheck::default(),
            sample_at: Instant::now(),
            next: None,
            release: None,
        }
    }
    pub fn features(&self) -> [bool; 2] {
        self.settings.features
    }
    pub fn gaps(&self) -> [u64; 2] {
        self.settings.gaps
    }
    pub fn delay(&self) -> u32 {
        self.settings.delay
    }
    pub fn count(&self) -> u32 {
        self.settings.sets
    }
    pub fn tracking(&self) -> bool {
        self.settings.tracking
    }
    pub fn estimate(&self) -> String {
        if !self.tracking() {
            return "Off".into();
        }
        self.live.display()
    }
    pub fn target(&self) -> u32 {
        if self.settings.high_target { 85 } else { 65 }
    }
    pub fn eta(&self) -> Option<String> {
        if !self.tracking() {
            return None;
        }
        let gap = (self.target() * 100).saturating_sub(self.live.value?);
        let n = (gap as f64 / 100. / self.live.gain()?).ceil();
        // Include extra M1 strings when the calibrated combo is faster than M2.
        let ms = self.average_ms.unwrap_or_else(|| {
            let string = u64::from(self.delay()) + u64::from(M1_CLICK_MS);
            let mut cycle =
                string + u64::from(self.delay()) + self.settings.gaps.iter().sum::<u64>();
            while cycle < M2_COOLDOWN.as_millis() as u64 {
                cycle += string;
            }
            (cycle + 500) as f64
        });
        let secs = (n * ms / 1000.).ceil() as u64;
        Some(format!(
            "{:02}:{:02}:{:02}",
            secs / 3600,
            secs / 60 % 60,
            secs % 60
        ))
    }
    fn save(&mut self) {
        let s = &self.settings;
        if fs::write(
            &self.path,
            format!(
                "{} {} {} {} {} {} {} {} {} {} {}",
                s.delay,
                s.start,
                s.end,
                s.reps,
                s.sets,
                s.gaps[0],
                s.gaps[1],
                s.features[0] as u8,
                s.features[1] as u8,
                self.target(),
                s.tracking as u8
            ),
        )
        .is_err()
        {
            self.message = "Settings could not be saved".into();
        }
    }
    pub fn editing(&self, i: usize) -> Option<&str> {
        self.edit
            .as_ref()
            .filter(|(k, _)| *k == i)
            .map(|(_, s)| s.as_str())
    }
    pub fn commit(&mut self) -> bool {
        let Some((idx, s)) = self.edit.take() else {
            return true;
        };
        if s.is_empty() {
            return true;
        }
        let Ok(delay) = s.parse::<u32>() else {
            return false;
        };
        let minimum = if idx == 0 { 600 } else { 50 };
        if !(minimum..=1500).contains(&delay) {
            self.message = format!("Enter {minimum}–1500 ms");
            return false;
        }
        if idx == 0 {
            self.confirmed_drain = None;
            self.settings.delay = delay;
        } else {
            self.settings.gaps[idx - 1] = delay as u64;
        }
        self.average_ms = None;
        self.save();
        true
    }
    pub fn key(&mut self, key: u16) {
        match key {
            VK_ESCAPE => self.edit = None,
            VK_RETURN => {
                self.commit();
            }
            VK_TAB => {
                let idx = self.edit.as_ref().unwrap().0;
                if self.commit() && idx < 2 {
                    self.edit = Some((idx + 1, String::new()));
                }
            }
            _ => {
                if let Some((_, s)) = &mut self.edit {
                    match key {
                        VK_BACK => {
                            s.pop();
                        }
                        VK_0..=VK_9 | VK_NUMPAD0..=VK_NUMPAD9 if s.len() < 6 => {
                            s.push(char::from(b'0' + (key & 15) as u8))
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    pub fn act(&mut self, c: Control) {
        use Control::*;
        self.message.clear();
        let pending = std::mem::take(&mut self.confirm_m1);
        match c {
            ConfirmM1(yes) => {
                if !pending {
                    return;
                }
                if yes {
                    self.settings.delay = DEFAULT;
                    self.settings.gaps = DEFAULT_GAPS;
                    self.average_ms = None;
                    self.confirmed_drain = self.meter.drain();
                    self.message = "Four M1s confirmed. Default timings saved.".into();
                    self.save();
                } else {
                    self.message =
                        "Timings unchanged. Adjust the burst or try Auto Check again.".into();
                }
            }
            Tab(panel) => self.panel = panel,
            Edit(i) => self.edit = Some((i, String::new())),
            Adjust(step) => {
                self.confirmed_drain = None;
                self.average_ms = None;
                self.settings.delay = if step == 0 {
                    DEFAULT
                } else {
                    (self.delay() as i32 + step).clamp(600, 1500) as u32
                };
                self.save();
            }
            Gap(i, delta) => {
                let old = self.settings.gaps[i];
                self.settings.gaps[i] = if delta == 0 {
                    DEFAULT_GAPS[i]
                } else {
                    (old as i32 + delta).clamp(50, 1500) as u64
                };
                self.average_ms = None;
                self.save();
            }
            Feature(i) => {
                self.settings.features[i] = !self.settings.features[i];
                if i == 1 && self.settings.features[i] {
                    self.message = "Auto · Style in 1, Scalar in 2".into();
                }
                self.save();
            }
            DisableLimit => {
                self.settings.tracking = false;
                self.save();
            }
            HighTarget(high) => {
                self.settings.tracking = true;
                self.settings.high_target = high;
                self.save();
            }
            Check | Auto | FatigueTest => {
                self.scalar = Default::default();
                self.test_sets = (c == FatigueTest).then_some(0);
                self.rhythm = Rhythm::default();
                self.trial = Trial::default();
                self.auto = c != Check;
                self.retry = false;
                self.checking = c == Check;
                self.default_trial = false;
                self.assisted = false;
                self.suggestion = None;
                self.set_started = None;
                self.bag = Default::default();
                if c == FatigueTest || (c == Auto && self.tracking()) {
                    self.live.begin();
                }
                self.drops = 0;
                self.phase = Phase::First;
                self.started = None;
                self.clicks = 0;
                self.refills = 0;
                self.full_sample = false;
                self.resting = None;
                self.warmup = self.auto.then(|| Warmup::new(0));
                self.next = Some(Instant::now() + Duration::from_millis(700));
            }
        }
    }
    pub fn testing(&self) -> bool {
        self.next.is_some()
    }
    fn release(&mut self) {
        if self.release.take().is_some() {
            button(if self.phase == Phase::Heavy {
                MOUSEEVENTF_RIGHTUP
            } else {
                MOUSEEVENTF_LEFTUP
            });
        }
    }
    pub fn stop(&mut self, why: &str) {
        self.scalar = Default::default();
        self.warmup = None;
        self.resting = None;
        self.unreadable_since = None;
        self.audio = None;
        self.rhythm = Rhythm::default();
        self.release();
        self.next = None;
        self.desktop = Stream::default();
        self.started = None;
        self.default_trial = false;
        self.message = why.into();
    }
    pub(crate) fn uses_scalar(&self) -> bool {
        self.training() && self.settings.features[1]
    }
    fn scalar_due(&self) -> bool {
        self.uses_scalar()
            && !self.scalar.done()
            && self.phase == Phase::First
            && self.started.is_none()
            && !self.retry
            && self.release.is_none()
            && self.rhythm.key.is_none()
            && self.resting.is_none()
            && self
                .warmup
                .as_ref()
                .is_none_or(|w| w.step == RunStep::Start && w.held == [false; 2])
    }
    pub fn free_mouse(&self) -> bool {
        !self.scalar.busy()
            && self.unreadable_since.is_none()
            && self.warmup.is_none()
            && self.resting.is_none()
            && self.release.is_none()
            && self.rhythm.key.is_none()
    }
    pub fn wait_for_food(&mut self) {
        self.scalar.boundary();
        self.phase = Phase::First;
        self.retry = false;
        self.started = None;
        self.drops = 0;
        // Auto Eat now verifies the original hotbar selection before returning.
        self.next = Some(Instant::now());
    }
    fn probing_m1(&self) -> bool {
        self.checking && self.suggestion.is_none()
    }
    pub fn audio_status(&self) -> &str {
        if self.assisted {
            "Sound assisted"
        } else {
            self.audio.as_ref().map_or("Auto Check", |a| a.status)
        }
    }
    pub fn scalar_note(&self) -> Option<&'static str> {
        (!self.scalar.note.is_empty() && self.scalar.note != "Buff active")
            .then_some(self.scalar.note)
    }
    pub fn status(&self) -> String {
        if self.scalar.busy() {
            return "Checking Scalar · Slot 2".into();
        }
        if self.unreadable_since.is_some() {
            return "Reading stamina…".into();
        }
        if self.rhythm.waiting.is_some() {
            return "Charging Rhythm…".into();
        }
        if let Some(pct) = self.resting {
            return format!("Rest   {pct}% → 60%");
        }
        if let Some(run) = &self.warmup {
            let label = if run.retries > 0 && run.step != RunStep::Hold {
                "Retry sprint"
            } else {
                "Run in place"
            };
            return if run.percent == 0 {
                format!("Run in place to {}%", run.target)
            } else {
                format!("{label}   {}% → {}%", run.percent, run.target)
            };
        }
        if self.default_trial {
            return "Watch for 4 M1s · default speed".into();
        }
        if self.probing_m1() {
            return if self.started.is_none() {
                "Check M1 speed".into()
            } else {
                format!(
                    "M1 speed   {}% → {}%",
                    self.recovery.initial as u16 * 100 / 232,
                    self.recovery.low as u16 * 100 / 232
                )
            };
        }
        if !self.training()
            && self.phase == Phase::Heavy
            && self.started.is_none()
            && self.m2_ready_at.is_some_and(|at| Instant::now() < at)
        {
            return "Waiting for M2 cooldown".into();
        }
        let mode = if self.retry {
            "Retry"
        } else if self.checking {
            "Check"
        } else {
            "Auto"
        };
        let phase = match self.phase {
            Phase::First => "M1",
            Phase::Heavy => "M2",
            Phase::Second => "M1 II",
        };
        format!(
            "{mode}   {phase}   {} / {} drops",
            self.drops,
            self.phase.target()
        )
    }
    pub fn window_ms(&self) -> u32 {
        if self.default_trial {
            return DEFAULT;
        }
        if self.checking && self.testing() {
            // Search both transitions from the minimum gap, regardless of saved settings.
            match self.phase {
                Phase::First => self.suggestion.unwrap_or(4000),
                Phase::Heavy => 1500,
                Phase::Second => self.suggestion.unwrap_or(DEFAULT) + 1500,
            }
        } else if self.phase == Phase::Heavy && self.testing() {
            750
        } else {
            self.delay()
        }
    }
    fn begin(&mut self, now: Instant, px: u8) {
        if self.phase == Phase::First && self.set_started.is_none() {
            self.set_started = Some(now);
        }
        if let Some(a) = &mut self.audio {
            a.begin();
        }
        self.trial.clicks.clear();
        self.started = Some(now);
        self.burst_at = now;
        self.sample_at = now + Duration::from_millis(25);
        self.meter = Meter::start(px);
        self.recovery = RecoveryCheck::start(px);
        self.drops = 0;
        self.clicks = 0;
    }
    fn retry_m1_check(&mut self, now: Instant) {
        debug_assert!(self.checking);
        // A fresh combo keeps the measured gaps from the same attempt.
        self.default_trial = self.retry;
        self.retry = true;
        self.suggestion = if self.default_trial {
            Some(DEFAULT)
        } else {
            self.suggestion.map(|ms| (ms + 225).min(1500))
        };
        self.trial = Trial::default();
        self.phase = Phase::First;
        self.drops = 0;
        // Keep the previous M2 cooldown out of the calibration measurement.
        self.next = Some(self.after_m2(now + Duration::from_millis(BETWEEN_SETS_MS)));
    }
    fn after_m2(&self, requested: Instant) -> Instant {
        self.m2_ready_at
            .map_or(requested, |ready| requested.max(ready))
    }
    fn training(&self) -> bool {
        self.auto && self.test_sets.is_none()
    }
    fn continue_m1(&mut self, now: Instant) {
        self.phase = Phase::First;
        self.retry = false;
        self.drops = 0;
        self.next = Some(now + Duration::from_millis(u64::from(M1_CLICK_MS)));
    }
    fn schedule_phase(&mut self, requested: Instant) {
        self.next = Some(if self.phase == Phase::Heavy {
            self.after_m2(requested)
        } else {
            requested
        });
    }
    fn timed_m1(&self, elapsed: Duration) -> bool {
        // A missing HUD edge can otherwise repeat an entire calibrated string.
        // Keep the calibration and seven-set measurement strict.
        self.auto
            && !self.default_trial
            && self.test_sets.is_none()
            && self.phase != Phase::Heavy
            && (self.drops == 3
                || ((1..=2).contains(&self.drops)
                    && self.confirmed_drain.zip(self.meter.drain()).is_some_and(
                        |((amount, span), (actual, duration))| {
                            actual.abs_diff(amount) <= amount / 6
                                && duration.abs_diff(span) <= span / 4
                        },
                    )))
            && self.clicks >= 4
            && elapsed >= Duration::from_millis(self.delay() as u64)
    }
    fn finish(&mut self, now: Instant) {
        self.release();
        let start = self.started.take();
        if self.default_trial {
            self.stop("Default M1 test finished");
            self.confirm_m1 = true;
            self.panel = Panel::Adjustment;
            return;
        }
        if self.probing_m1() {
            self.suggestion = self.recovery.suggested();
            if self.suggestion.is_none() {
                self.retry_m1_check(now);
                return;
            }
            // Recovery has already delayed M2. Start a fresh string to time it.
            self.drops = 0;
            self.next = Some(now + Duration::from_millis(BETWEEN_SETS_MS));
            return;
        }
        if self.checking {
            if self.drops < self.phase.target() {
                if self.phase == Phase::Heavy {
                    self.stop("No M2 stamina drop");
                } else {
                    self.retry_m1_check(now);
                }
                return;
            }
            if self.phase != Phase::First {
                let index = usize::from(self.phase == Phase::Second);
                if !self
                    .trial
                    .transition(index, start.unwrap(), self.meter.drops[0])
                {
                    if self.phase == Phase::Second {
                        self.retry_m1_check(now);
                    } else {
                        self.stop("Timing unavailable");
                    }
                    return;
                }
            }
            self.trial.previous_end = Some(now);
            if self.phase == Phase::Second {
                self.confirmed_drain = None;
                self.settings.delay = self.suggestion.take().unwrap();
                self.settings.gaps = self.trial.gaps;
                self.average_ms = None;
                self.stop(if self.assisted {
                    "Timings saved with sound assist"
                } else {
                    "M1 and M2 timings applied"
                });
                self.save();
                return;
            }
        }
        if self.drops < self.phase.target()
            && !start.is_some_and(|t| self.timed_m1(now.duration_since(t)))
        {
            if self.training() && self.phase == Phase::Heavy {
                // A missing M2 response must not block M1 or credit a set.
                self.continue_m1(now);
            } else if self.phase == Phase::Heavy && self.retry {
                self.stop("M2 unverified twice");
            } else if self.retry && self.training() {
                // Keep Auto on the saved timings. An uncertain set earns no
                // credit, but repeated misses must not bypass the fatigue limit.
                if self.tracking() {
                    self.live.recheck();
                }
                self.continue_m1(now);
            } else if self.retry {
                self.stop("M1 unverified twice. Run Auto Check before the fatigue test.");
            } else {
                self.retry = true;
                self.drops = 0;
                let retry_ms = if self.training() {
                    u64::from(M1_CLICK_MS)
                } else {
                    1200
                };
                self.schedule_phase(now + Duration::from_millis(retry_ms));
            }
            return;
        }
        if !self.checking {
            self.retry = false;
        }
        let cooldown = match self.phase {
            Phase::First => {
                let planned = now + Duration::from_millis(self.settings.gaps[0]);
                if self.training() && self.after_m2(planned) > planned {
                    // Keep throwing whole M1 strings until the next legal M2 link.
                    self.continue_m1(now);
                    return;
                }
                self.phase = Phase::Heavy;
                self.settings.gaps[0]
            }
            Phase::Heavy => {
                self.phase = Phase::Second;
                self.settings.gaps[1]
            }
            Phase::Second => {
                self.scalar.boundary();
                self.phase = Phase::First;

                let next_string_ms = if self.training() {
                    u64::from(M1_CLICK_MS)
                } else {
                    BETWEEN_SETS_MS
                };
                if self.training()
                    && let Err(reason) = self.bag.finished()
                {
                    self.stop(reason);
                    return;
                }
                if !self.tracking() && self.test_sets.is_none() {
                    self.set_started = None;
                    self.continue_m1(now);
                    return;
                }
                if let Some(start) = self.set_started.take() {
                    let elapsed =
                        now.duration_since(start).as_secs_f64() * 1000. + next_string_ms as f64;
                    self.average_ms = Some(
                        self.average_ms
                            .map_or(elapsed, |ms| 0.75 * ms + 0.25 * elapsed),
                    );
                }
                self.live.after_unit();
                if let Some(done) = &mut self.test_sets {
                    *done += 1;
                    self.drops = 0;
                    self.next = Some(now + Duration::from_millis(BETWEEN_SETS_MS));
                    return;
                }
                self.settings.sets = self.count().saturating_add(1);
                self.save();
                next_string_ms
            }
        };
        self.drops = 0;
        self.schedule_phase(now + Duration::from_millis(if self.checking { 50 } else { cooldown }));
    }
    fn due(&self, now: Instant) -> bool {
        self.started.is_some_and(|start| {
            now.duration_since(start) < Duration::from_millis(self.window_ms() as u64)
        }) && now >= self.burst_at
            && !(self.probing_m1() && self.drops >= 4)
            && self.release.is_none()
            && (self.phase != Phase::Heavy || self.meter.candidate.is_none())
    }
    fn clicked(&mut self, now: Instant) {
        if self.checking {
            self.trial.clicks.push(now);
        }
        self.clicks += 1;
        let (hold, interval) = if self.phase == Phase::Heavy {
            // Right-clicks within one burst belong to a single M2 attempt.
            // Keep the deadline across retries, interruptions and quick restarts.
            self.m2_ready_at = Some(now + M2_COOLDOWN);
            (30, 125)
        } else {
            (20, u64::from(M1_CLICK_MS))
        };
        self.release = Some(now + Duration::from_millis(hold));
        self.burst_at = now + Duration::from_millis(interval);
    }
    fn pause_for_stamina(&mut self, now: Instant, px: u8) -> bool {
        // The HUD spans 232 pixels. Round down for 10%, up for 60%.
        if px <= 23 || self.resting.is_some() {
            self.release();
            self.warmup = None;
            self.full_sample = false;
            self.started = None;
            self.drops = 0;
            if !self.checking {
                self.retry = false;
            }
            // Rest interrupts the set. Resume with the M1 string that leads into M2.
            self.phase = Phase::First;
            self.set_started = None;
            if self.checking {
                self.trial = Trial::default();
                self.suggestion = self.default_trial.then_some(DEFAULT);
            }
            self.resting = (px < 140).then_some(px as u16 * 100 / 232);
            self.next = Some(now + Duration::from_millis(150));
            return true;
        }
        if !self.auto || self.warmup.is_some() || self.phase == Phase::Heavy || px < 230 {
            self.full_sample = false;
            return false;
        }
        if !self.full_sample {
            self.full_sample = true;
            if self.started.is_none() {
                self.next = Some(now + Duration::from_millis(50));
                return true;
            }
            return false;
        }
        self.release();
        self.full_sample = false;
        self.refills += 1;
        self.warmup = Some(Warmup::new(self.refills));
        self.started = None;
        self.drops = 0;
        self.next = Some(now + Duration::from_millis(100));
        true
    }
    fn missed_reading(&mut self, now: Instant) -> bool {
        self.release();
        // Never leave movement held while waiting for a readable frame.
        if self.warmup.is_some() {
            self.warmup = Some(Warmup::new(self.refills));
        }
        let since = *self.unreadable_since.get_or_insert(now);
        self.next = Some(now + Duration::from_millis(60));
        now.duration_since(since) >= Duration::from_millis(1500)
    }
    fn after_fatigue(&mut self, reading: Result<(), &'static str>) -> bool {
        if let Err(reason) = reading {
            self.stop(reason);
        } else if self.live.reached(self.target()) {
            self.stop(&format!("{}% fatigue goal reached", self.target()));
        } else if self.test_sets == Some(TEST_SETS) {
            self.stop("7 sets complete");
        } else {
            return true;
        }
        false
    }
    pub fn tick(&mut self, game: HWND, cancel: bool) {
        let Some(next) = self.next else { return };
        let now = Instant::now();
        if self.release.is_some_and(|t| now >= t) {
            self.release();
        }
        if cancel
            || unsafe { GetForegroundWindow() != game || GetAsyncKeyState(VK_ESCAPE as i32) < 0 }
        {
            self.stop("Stopped");
            return;
        }
        if self.auto && (self.tracking() || self.test_sets.is_some()) && self.live.waiting() {
            let Some(result) = self.live.poll(game) else {
                return;
            };
            if !self.after_fatigue(result) {
                return;
            }
        }
        if self.checking {
            let listener = self.audio.get_or_insert_with(|| {
                let mut pid = 0;
                unsafe {
                    GetWindowThreadProcessId(game, &mut pid);
                }
                crate::punch_audio::Listener::start(pid)
            });
            listener.poll(self.started);
        }
        if let Some(key) = &mut self.rhythm.key {
            match key.poll(game) {
                Some(true) => self.rhythm.key = None,
                Some(false) => {
                    self.stop("Rhythm interrupted");
                    return;
                }
                None if self.auto && self.test_sets.is_none() => {}
                None => return,
            }
        }
        if now < next {
            return;
        }
        // Initial warmup is not free_mouse(). Gate before its very first
        // movement, then at completed set boundaries, never between punches.
        if self.uses_scalar()
            && !self.scalar.done()
            && (self.release.is_some() || self.rhythm.key.is_some())
        {
            return;
        }
        if self.scalar_due() {
            if let Err(reason) = self.scalar.tick(game, crate::eat::supplement::Kind::Scalar) {
                self.stop(reason);
            }
            return;
        }
        if self.started.is_none() || now >= self.sample_at {
            // During the burst only the five rows of stamina matter. Always use
            // a full capture for Rhythm, fatigue, and any uncertain stamina read.
            let strip = if self.started.is_some() && (!self.training() || !self.bag.needs_frame()) {
                self.desktop.inspect(
                    game,
                    crate::combat::STAMINA_AREA,
                    crate::combat::stamina_strip,
                )
            } else {
                self.desktop.prepare(game);
                None
            };
            let frame = if strip.is_none() {
                crate::eat::windows::visible_hud(game)
            } else {
                None
            };
            let Some(px) = strip.or_else(|| frame.as_ref().and_then(crate::combat::stamina_pixels))
            else {
                if self.missed_reading(now) {
                    let why = match crate::dimensions(game) {
                        Ok(((800, 599), _)) if frame.is_some() => "Blue stamina bar hidden",
                        Ok(((800, 599), _)) | Err(_) => "Roblox capture failed",
                        Ok(_) => "Restore Roblox to 800 × 599",
                    };
                    self.stop(why);
                }
                return;
            };
            self.unreadable_since = None;
            if self.training()
                && let Some(img) = frame.as_ref()
            {
                self.bag.observe(img);
                if self.bag.stalled() {
                    self.stop(&format!(
                        "No fatigue gain for {} sets. Check the bag.",
                        crate::overlay::fatigue::BAG_CHECK_SETS
                    ));
                    return;
                }
            }
            if self.pause_for_stamina(now, px) {
                return;
            }
            if let Some(run) = &mut self.warmup {
                if !ready(game)
                    || (run.step == RunStep::Start
                        && [VK_W, VK_S]
                            .iter()
                            .any(|&key| unsafe { GetAsyncKeyState(key as i32) < 0 }))
                {
                    self.stop("Release movement keys and retry");
                    return;
                }
                match run.advance(Instant::now(), px, |events| {
                    let pair = events.map(|(key, down)| crate::combat::movement_input(key, down));
                    crate::eat::windows::send_batch(&pair)
                }) {
                    Ok(Some(ms)) => self.next = Some(Instant::now() + Duration::from_millis(ms)),
                    Ok(None) => {
                        self.warmup = None;
                        self.next = Some(Instant::now() + Duration::from_millis(150));
                    }
                    Err(()) => self.stop("Sprint input blocked"),
                }
                return;
            }
            if let Some(start) = self.started {
                let ms = Instant::now().duration_since(start).as_millis() as u32;
                if self.probing_m1() {
                    self.recovery.observe(px, ms);
                }
                self.meter.observe(px, ms);
                self.drops = self.meter.drops.len();
                self.sample_at = now + Duration::from_millis(25);
            } else {
                if self.settings.features[0] && self.phase != Phase::Heavy {
                    let charge = rhythm_charge(frame.as_ref().unwrap());
                    let now = Instant::now();
                    if self.auto && self.test_sets.is_none() {
                        if self.rhythm.tap_while_training(charge, now) {
                            self.rhythm.key = crate::eat::windows::Pending::key(game, VK_R);
                        }
                    } else {
                        let waited = self.rhythm.waiting.is_some();
                        match self.rhythm.check(charge, now, self.checking) {
                            RhythmAction::Tap => {
                                self.rhythm.key = crate::eat::windows::Pending::key(game, VK_R);
                                if self.rhythm.key.is_none() {
                                    self.stop("Rhythm key blocked");
                                    return;
                                }
                                self.next = Some(now + Duration::from_millis(150));
                                return;
                            }
                            RhythmAction::Wait => {
                                self.next = Some(
                                    now + Duration::from_millis(if self.rhythm.missing {
                                        45
                                    } else {
                                        150
                                    }),
                                );
                                return;
                            }
                            RhythmAction::Timeout => {
                                self.stop("Rhythm not full. Check bar visibility.");
                                return;
                            }
                            RhythmAction::Ready => {
                                if self.checking && waited && self.phase == Phase::Second {
                                    // Charging invalidates the M2-to-M1 measurement.
                                    self.phase = Phase::First;
                                    self.trial = Trial::default();
                                    self.next = Some(self.after_m2(now));
                                    return;
                                }
                            }
                        }
                    }
                }
                self.begin(Instant::now(), px);
            }
        }
        let now = Instant::now();
        let elapsed = now.duration_since(self.started.unwrap());
        // Only supplement a partial M1 string during the calibration combo.
        // Keep the original drop times for measuring the M2 -> M1 transition.
        if self.checking
            && !self.probing_m1()
            && self.phase != Phase::Heavy
            && (1..=3).contains(&self.drops)
            && self.clicks >= 4
            && self.meter.candidate.is_none()
            && self
                .audio
                .as_ref()
                .is_some_and(|a| a.supports(&self.meter.drops, &self.meter.falls))
        {
            self.drops = 4;
            self.assisted = true;
        }
        let enough = self.drops >= self.phase.target();
        let complete = if self.probing_m1() {
            self.recovery.recovered || elapsed >= Duration::from_millis(self.window_ms() as u64)
        } else {
            enough
                || self.timed_m1(elapsed)
                || elapsed >= Duration::from_millis(self.window_ms() as u64 + 300)
        };
        if complete {
            self.finish(now);
            return;
        }
        if !self.due(now) {
            return;
        }
        if !ready(game) {
            self.stop("Input interrupted");
            return;
        }
        let mut p = POINT { x: 400, y: 255 };
        unsafe {
            let mut actual = POINT::default();
            if crate::ClientToScreen(game, &mut p) == 0
                || WindowFromPoint(p) != game
                || (self.clicks == 0 && SetCursorPos(p.x, p.y) == 0)
                || GetCursorPos(&mut actual) == 0
                || WindowFromPoint(actual) != game
                || (actual.x - p.x).abs() > 100
                || (actual.y - p.y).abs() > 100
                || !ready(game)
                || !button(if self.phase == Phase::Heavy {
                    MOUSEEVENTF_RIGHTDOWN
                } else {
                    MOUSEEVENTF_LEFTDOWN
                })
            {
                self.stop("Click blocked");
                return;
            }
        }
        self.clicked(Instant::now());
    }
}
impl Drop for Strike {
    fn drop(&mut self) {
        self.release();
    }
}
fn button(flags: u32) -> bool {
    send(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                ..Default::default()
            },
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> Strike {
        Strike::load(
            std::env::temp_dir().join(format!("mighty-rust-sp-check-{}", std::process::id())),
        )
    }

    #[test]
    fn only_auto_reserves_food_key_two_for_scalar() {
        for (control, enabled, first_key) in [
            (Control::Auto, true, 3),
            (Control::Auto, false, 2),
            (Control::FatigueTest, true, 2),
            (Control::Check, true, 2),
        ] {
            let mut s = setup();
            s.settings.features[1] = enabled;
            s.settings.tracking = false;
            s.act(control);
            assert_eq!(crate::eat::food_start(0, s.uses_scalar()) + 1, first_key);
        }
    }

    #[test]
    fn scalar_only_precedes_real_auto_and_never_a_burst() {
        for (control, expected) in [
            (Control::Auto, true),
            (Control::FatigueTest, false),
            (Control::Check, false),
        ] {
            let mut s = setup();
            s.settings.features[1] = true;
            s.settings.tracking = false;
            s.act(control);
            assert_eq!(s.scalar_due(), expected);
            s.started = Some(Instant::now());
            assert!(!s.scalar_due());
            s.started = None;
            s.phase = Phase::Heavy;
            assert!(!s.scalar_due());
            s.phase = Phase::First;
            s.settings.features[1] = false;
            assert!(!s.scalar_due());
        }
    }

    #[test]
    fn transient_capture_failure_waits_without_counting() {
        let mut s = setup();
        s.act(Control::Auto);
        let now = Instant::now();
        assert!(!s.missed_reading(now));
        assert!(!s.free_mouse());
        assert!(s.testing());
        assert_eq!(s.count(), 0);
        assert!(!s.missed_reading(now + Duration::from_millis(1499)));
        assert!(s.missed_reading(now + Duration::from_millis(1500)));
        s.stop("Stopped");
        assert!(s.unreadable_since.is_none());
    }
    #[test]
    fn in_place_sprint_retries_a_stall_and_releases_both_keys() {
        let mut run = Warmup::new(0);
        let start = Instant::now();
        let mut events = Vec::new();
        for (ms, px, delay) in [
            (0, 232, Some(100)),
            (100, 232, Some(100)),
            (1280, 232, Some(100)),
            (3099, 232, Some(100)),
            (3100, 232, Some(200)),
            (3300, 232, Some(100)),
            (3400, 232, Some(100)),
            (6000, 200, Some(100)),
            (6400, 180, Some(100)),
            (6600, 162, None),
        ] {
            let result = run.advance(start + Duration::from_millis(ms), px, |pair| {
                events.push(pair);
                2
            });
            assert_eq!(result, Ok(delay));
            if run.step == RunStep::Gap {
                assert_eq!(run.held, [false, false]);
            }
        }
        assert_eq!(run.retries, 1);
        let sequence = [
            [(VK_W, true), (VK_W, false)],
            [(VK_S, true), (VK_W, true)],
            [(VK_S, false), (VK_W, false)],
        ];
        assert_eq!(events, sequence.repeat(2));
        assert_eq!(run.held, [false, false]);
    }
    #[test]
    fn full_refills_and_low_stamina_preserve_test_progress() {
        let mut s = setup();
        let now = Instant::now();
        for mode in [Control::Auto, Control::FatigueTest] {
            s.act(mode);
            assert_eq!(s.warmup.take().unwrap().target, 70);
            for target in [70, 50, 50] {
                s.begin(now, 215);
                s.drops = 3;
                assert!(!s.pause_for_stamina(now, 232));
                assert!(!s.pause_for_stamina(now, 200));
                assert!(!s.pause_for_stamina(now, 232));
                assert!(s.pause_for_stamina(now, 232));
                assert_eq!(s.warmup.take().unwrap().target, target);
                assert_eq!(s.drops, 0);
            }
            s.phase = Phase::Second;
            s.begin(now, 40);
            assert!(!s.pause_for_stamina(now, 24));
            for px in [23, 50, 139] {
                assert!(s.pause_for_stamina(now, px));
                assert!(s.resting.is_some() && s.started.is_none());
            }
            assert!(s.pause_for_stamina(now, 140));
            assert!(s.resting.is_none());
            assert_eq!(s.phase, Phase::First);
            assert!(!s.pause_for_stamina(now, 140));
            let start = s.next.unwrap();
            s.begin(start, 140);
            s.drops = 4;
            s.finish(start + Duration::from_secs(1));
            assert_eq!(s.phase, Phase::Heavy);
            assert_eq!(s.test_sets, (mode == Control::FatigueTest).then_some(0));
            assert_eq!(s.count(), 0);
            s.stop("Stopped");
        }
    }
    fn read_fatigue(s: &mut Strike, sample: Option<u32>) -> bool {
        assert!(s.live.waiting());
        let result = s.live.accept(sample);
        assert!(!s.live.waiting());
        s.after_fatigue(result)
    }
    #[test]
    fn seven_set_test_uses_live_readings_and_keeps_training_count() {
        let mut s = setup();
        s.settings.sets = 9;
        s.act(Control::Tab(Panel::Training));
        s.act(Control::FatigueTest);
        assert!(read_fatigue(&mut s, Some(1)));
        s.warmup = None;
        for i in 0..21 {
            let start = s.next.unwrap();
            s.begin(start, 160);
            s.drops = s.phase.target();
            s.finish(start + Duration::from_millis(800));
            assert_eq!(s.test_sets, Some((i + 1) / 3));
            if i % 3 == 2 {
                assert_eq!(read_fatigue(&mut s, Some(i / 3 + 1)), i < 20);
            }
            assert_eq!(s.testing(), i < 20);
            assert_eq!(s.count(), 9);
        }
        assert_eq!(s.panel, Panel::Training);
        assert_eq!(s.message, "7 sets complete");
        assert_eq!(format!("{:.5}", s.live.gain().unwrap()), "0.00857");
        assert_eq!(s.estimate(), "0.07%");
    }
    #[test]
    fn delay_entry_tabs_only_through_the_three_timings() {
        let mut s = setup();
        s.act(Control::Edit(0));
        for key in [VK_8, VK_0, VK_0, VK_RETURN] {
            s.key(key);
        }
        assert_eq!(s.delay(), 800);
        s.act(Control::Edit(0));
        for key in [VK_5, VK_9, VK_9, VK_RETURN] {
            s.key(key);
        }
        assert_eq!(s.delay(), 800);
        s.act(Control::Edit(0));
        for key in [VK_NUMPAD1, VK_2, VK_0, VK_0, VK_TAB] {
            s.key(key);
        }
        assert_eq!(s.delay(), 1200);
        assert_eq!(s.editing(1), Some(""));
        s.key(VK_TAB);
        assert_eq!(s.editing(2), Some(""));
        s.key(VK_TAB);
        assert!(s.edit.is_none());
    }
    #[test]
    fn unreadable_fatigue_stops_on_selected_panel_and_retry_reads_afresh() {
        for panel in [Panel::Training, Panel::Adjustment] {
            let mut s = setup();
            s.act(Control::Tab(panel));
            s.act(Control::Auto);
            assert!(!read_fatigue(&mut s, None));
            assert!(!s.testing());
            assert!(s.message.contains("unreadable"));
            assert_eq!(s.panel, panel);
            s.act(Control::Auto);
            assert!(read_fatigue(&mut s, Some(6450)));
            assert_eq!(s.estimate(), "64.50%");
            assert_eq!(s.count(), 0);
        }
    }

    #[test]
    fn auto_keeps_order_when_one_stamina_edge_is_missing() {
        let mut s = setup();
        s.act(Control::Auto);
        let mut next = Instant::now();
        let mut previous = None;
        s.settings.delay = 1275;
        s.settings.gaps = [500, 875];
        for _ in 0..10 {
            for phase in [Phase::First, Phase::Heavy, Phase::Second] {
                assert_eq!(s.phase, phase);
                s.begin(next, 200);
                let duration = if phase == Phase::Heavy {
                    if let Some(prev) = previous {
                        assert!(next.duration_since(prev) >= M2_COOLDOWN);
                    }
                    previous = Some(next);
                    s.clicked(next);
                    s.release = None;
                    s.drops = 1;
                    Duration::from_millis(100)
                } else {
                    s.drops = 3;
                    s.clicks = 10;
                    assert!(!s.timed_m1(Duration::from_millis(500)));
                    Duration::from_millis(s.delay() as u64)
                };
                s.finish(next + duration);
                assert!(!s.retry);
                next = s.next.unwrap();
            }
        }
        assert_eq!(s.count(), 10);
        for mode in [Control::Check, Control::FatigueTest] {
            s.act(mode);
            s.drops = 3;
            s.clicks = 10;
            assert!(!s.timed_m1(Duration::from_secs(2)));
        }
    }
    #[test]
    fn m2_cooldown_survives_misses_and_restarts_without_delaying_second_m1() {
        let mut s = setup();
        s.act(Control::Auto);
        let now = Instant::now();
        s.phase = Phase::Heavy;
        s.begin(now, 200);
        s.clicked(now);
        s.release = None;
        let last = now + Duration::from_millis(125);
        assert!(s.due(last));
        s.clicked(last);
        s.release = None;
        s.finish(now + Duration::from_millis(1050));
        assert_eq!(s.phase, Phase::First);
        assert_eq!(s.next, Some(now + Duration::from_millis(1100)));
        assert_eq!(s.count(), 0);
        s.stop("Stopped");
        s.act(Control::Auto);
        s.begin(now + Duration::from_secs(2), 200);
        s.drops = 4;
        s.finish(now + Duration::from_secs(3));
        assert_eq!(s.phase, Phase::First);
        assert_eq!(s.next, Some(now + Duration::from_millis(3050)));
        s.begin(s.next.unwrap(), 180);
        s.drops = 4;
        s.finish(now + Duration::from_millis(4050));
        assert_eq!(s.phase, Phase::Heavy);
        assert!(s.next.unwrap() >= last + M2_COOLDOWN);
        let next = s.next.unwrap();
        s.begin(next, 180);
        s.clicked(next);
        s.release = None;
        s.drops = 1;
        s.finish(next + Duration::from_millis(100));
        assert_eq!(s.phase, Phase::Second);
        assert_eq!(
            s.next,
            Some(next + Duration::from_millis(100 + DEFAULT_GAPS[1]))
        );
    }
    #[test]
    fn five_heavy_bursts_per_ten_combos() {
        let mut s = setup();
        s.act(Control::Auto);
        let mut now = Instant::now();
        for i in 0..15 {
            assert_eq!(s.phase, [Phase::First, Phase::Heavy, Phase::Second][i % 3]);
            s.begin(now, 180);
            s.drops = s.phase.target();
            now += Duration::from_secs(1);
            s.finish(now);
            let gap = [DEFAULT_GAPS[0], DEFAULT_GAPS[1], 50][i % 3];
            assert_eq!(s.next, Some(now + Duration::from_millis(gap)));
            now = s.next.unwrap();
        }
        assert_eq!(s.count(), 5);
    }
    #[test]
    fn continuous_auto_preserves_count_and_target_across_restarts() {
        let dir =
            std::env::temp_dir().join(format!("mighty-rust-sp-tracking-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("striking-power.txt"),
            "1000 8300 8400 1 1 250 250 1 0 85",
        )
        .unwrap();
        let mut s = Strike::load(dir.clone());
        assert!(s.tracking());
        s.act(Control::DisableLimit);
        let mut s = Strike::load(dir.clone());
        assert!(!s.tracking());
        assert_eq!(s.target(), 85);
        s.act(Control::Auto);
        assert!(s.training() && s.bag.needs_frame());
        assert!(!s.live.waiting());
        for _ in 0..30 {
            let now = s.next.unwrap();
            s.begin(now, 160);
            s.drops = s.phase.target();
            s.finish(now + Duration::from_secs(1));
        }
        assert!(s.testing());
        assert_eq!(s.count(), 1);
        assert_eq!(s.eta(), None);
        assert_eq!(s.estimate(), "Off");
        s.stop("Stopped");
        s.act(Control::HighTarget(true));
        assert!(s.tracking());
        s.act(Control::Auto);
        assert!(!read_fatigue(&mut s, Some(8500)));
        assert!(!s.testing());
        assert_eq!(s.estimate(), "85.00%");
        fs::remove_file(s.path.clone()).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn target_switch_keeps_progress_and_updates_eta_and_auto_stop() {
        let dir =
            std::env::temp_dir().join(format!("mighty-rust-sp-target-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("striking-power.txt"),
            "1000 6400 6500 1 19 250 250 1 0",
        )
        .unwrap();
        let mut s = Strike::load(dir.clone());
        assert_eq!(s.target(), 65);
        s.act(Control::Auto);
        assert!(!read_fatigue(&mut s, Some(6500)));
        assert!(s.message.contains("65%"));
        s.act(Control::HighTarget(true));
        let mut s = Strike::load(dir.clone());
        assert_eq!(s.count(), 19);
        assert_eq!(s.features(), [true, false]);
        assert_eq!(s.target(), 85);
        s.act(Control::Auto);
        assert!(read_fatigue(&mut s, Some(8300)));
        assert!(s.testing());
        for sample in [8400, 8500] {
            s.phase = Phase::Second;
            s.drops = 4;
            s.finish(Instant::now());
            assert_eq!(read_fatigue(&mut s, Some(sample)), sample < 8500);
            if sample == 8400 {
                assert_eq!(s.eta().as_deref(), Some("00:00:06"));
            }
        }
        assert!(!s.testing() && s.message.contains("85%"));
        s.act(Control::Auto);
        assert!(!read_fatigue(&mut s, Some(8501)));
        assert!(!s.testing() && s.message.contains("85%"));
        s.act(Control::HighTarget(false));
        assert_eq!(Strike::load(dir.clone()).target(), 65);
        fs::remove_file(s.path.clone()).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn test_session_retry_then_pause_and_auto_65_stop() {
        let mut s = setup();
        s.act(Control::FatigueTest);
        let now = Instant::now();
        s.phase = Phase::Heavy;
        s.finish(now);
        assert!(s.retry && s.testing());
        assert_eq!(s.next, Some(now + Duration::from_millis(1200)));
        s.finish(now);
        assert!(!s.testing());
        assert_eq!(s.count(), 0);
        s.act(Control::Auto);
        assert!(read_fatigue(&mut s, Some(6490)));
        for n in 1..=2 {
            s.phase = Phase::Second;
            s.drops = 4;
            s.finish(now);
            assert_eq!(read_fatigue(&mut s, Some(6490 + 5 * n)), n == 1);
            assert_eq!(s.testing(), n == 1);
        }
        assert_eq!(s.estimate(), "65.00%");
        assert!(s.message.contains("65%"));
        assert!(!s.testing());
        s.act(Control::Auto);
        assert!(!read_fatigue(&mut s, Some(6500)));
        assert!(!s.testing());
    }

    #[test]
    fn duration_limits_whole_burst() {
        for duration in [600, 1000, 1500] {
            let mut s = setup();
            s.settings.delay = duration;
            s.act(Control::Auto);
            let start = Instant::now();
            s.begin(start, 220);
            for ms in 0..=1600 {
                let now = start + Duration::from_millis(ms);
                if s.due(now) {
                    s.clicked(now);
                    s.release = None;
                    assert!(ms < duration as u64);
                }
            }
            assert_eq!(s.clicks, duration.div_ceil(M1_CLICK_MS));
        }
    }
    #[test]
    fn calibration_probes_both_transitions_and_saves_together() {
        let dir = std::env::temp_dir().join(format!("mighty-rust-sp-save-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let mut s = Strike::load(dir.clone());
        s.act(Control::Check);
        let now = Instant::now();
        s.begin(now, 220);
        s.meter.observe(219, 30);
        s.meter.observe(220, 60);
        assert_eq!(s.meter.drops.len(), 0);
        for i in 0..4u32 {
            let px = 220 - i as u8 * 5;
            for (j, v) in [px - 2, px - 3, px - 5, px - 5, px - 5, px - 5]
                .into_iter()
                .enumerate()
            {
                s.meter.observe(v, 100 + i * 200 + j as u32 * 30);
            }
        }
        assert_eq!(s.meter.drops.len(), 4);
        // Four edges alone must not end calibration.
        assert_eq!(s.recovery.suggested(), None);
        for (t, px) in [
            (100, 219),
            (200, 213),
            (440, 210),
            (762, 205),
            (800, 205),
            (900, 205),
            (1000, 206),
            (1100, 207),
        ] {
            s.recovery.observe(px, t);
            assert_eq!(s.recovery.suggested(), None);
        }
        s.recovery.observe(208, 1140);
        s.finish(now + Duration::from_millis(1140));
        assert_eq!(s.suggestion, Some(775));
        assert!(s.testing() && !s.probing_m1());
        assert_eq!(s.window_ms(), 775);
        s.settings.gaps = [900, 1000];
        for (phase, click_ms) in [(Phase::First, 0), (Phase::Heavy, 250), (Phase::Second, 150)] {
            assert_eq!(s.phase, phase);
            assert_eq!(s.delay(), DEFAULT);
            assert_eq!(s.gaps(), [900, 1000]);
            let start = s.next.unwrap();
            s.begin(start, 220);
            s.trial.clicks.push(start + Duration::from_millis(click_ms));
            s.drops = phase.target();
            s.meter.drops = vec![click_ms as u32 + 35; s.drops];
            let end = start + Duration::from_millis(700);
            s.finish(end);
            if phase != Phase::Second {
                assert_eq!(s.next, Some(end + Duration::from_millis(50)));
            }
        }
        assert!(!s.testing());
        assert_eq!(s.delay(), 775);
        assert_eq!(s.gaps(), [300, 200]);
        assert_eq!(s.count(), 0);
        let saved = Strike::load(dir.clone());
        fs::remove_file(&s.path).unwrap();
        fs::remove_dir(dir).unwrap();
        assert_eq!((saved.delay(), saved.gaps()), (775, [300, 200]));
    }
    #[test]
    fn fourth_drop_can_begin_on_first_sample_after_debounce() {
        let mut meter = Meter::start(220);
        for (ms, px) in [(32, 215), (320, 210), (608, 205), (736, 200)] {
            for offset in [0, 32, 64, 96] {
                meter.observe(px, ms + offset);
            }
        }
        assert_eq!(meter.drops, [32, 320, 608, 736]);
        for i in 1..10 {
            meter.observe(200 - i, 832 + 32 * u32::from(i));
        }
        assert_eq!(meter.drops.len(), 5);
    }
    #[test]
    fn two_incomplete_checks_offer_one_default_trial_even_after_m2() {
        for failed in [Phase::First, Phase::Second] {
            let mut s = setup();
            s.act(Control::Check);
            s.suggestion = Some(1000);
            for attempt in 0..2 {
                for phase in [Phase::First, Phase::Heavy, Phase::Second] {
                    let start = s.next.unwrap();
                    assert_eq!(s.phase, phase);
                    s.begin(start, 220);
                    s.trial.clicks.push(start);
                    s.drops = if phase == failed {
                        3 - attempt % 4
                    } else {
                        phase.target()
                    };
                    s.meter.drops = vec![100; s.drops];
                    let end = start + Duration::from_millis(1300);
                    s.finish(end);
                    if phase == failed {
                        if attempt == 0 {
                            assert_eq!(s.next, Some(end + Duration::from_millis(1500)));
                            assert_eq!(s.window_ms(), 1225);
                            assert!(s.trial.previous_end.is_none());
                            assert!(s.status().contains("Retry"));
                        }
                        break;
                    }
                }
            }
            assert!(s.testing());
            assert_eq!(s.window_ms(), DEFAULT);
            assert!(s.default_trial);
            let start = s.next.unwrap();
            s.begin(start, 220);
            s.finish(start + Duration::from_millis(1300));
            assert!(s.confirm_m1 && !s.testing());
            s.act(Control::ConfirmM1(false));
            assert!(!s.confirm_m1 && !s.testing());
            assert_eq!((s.delay(), s.gaps(), s.count()), (DEFAULT, DEFAULT_GAPS, 0));
        }
    }
    #[test]
    fn auto_check_missing_drop_preserves_all_timings() {
        for fail in [Phase::Heavy, Phase::Second] {
            let mut s = setup();
            s.act(Control::Check);
            s.recovery.recovered = true;
            s.recovery.low_ms = 820;
            s.finish(Instant::now());
            for _ in 0..3 {
                if !s.testing() || s.retry {
                    break;
                }
                let start = s.next.unwrap();
                s.begin(start, 200);
                if s.phase != fail {
                    s.trial.clicks.push(start);
                    s.drops = s.phase.target();
                    s.meter.drops = vec![100; s.drops];
                }
                s.finish(start + Duration::from_millis(900));
            }
            assert_eq!((s.delay(), s.gaps()), (DEFAULT, DEFAULT_GAPS));
            assert_eq!(s.testing(), fail == Phase::Second);
        }
    }
    #[test]
    fn fast_steps_survive_overlapping_drain_but_smooth_drain_is_one_edge() {
        let mut fast = Meter::start(220);
        let mut smooth = Meter::start(220);
        let mut px = 220;
        for i in 1..=32u32 {
            px -= if i % 8 == 1 { 4 } else { 1 };
            fast.observe(px, i * 25);
            smooth.observe(220 - i as u8, i * 25);
        }
        assert_eq!(fast.drops, [25, 225, 425, 625]);
        assert_eq!(smooth.drops, [25]);
        smooth.observe(180, 825);
        smooth.observe(188, 850);
        smooth.observe(187, 875);
        smooth.observe(186, 900);
        assert_eq!(smooth.drops, [25]);
    }

    #[test]
    fn only_auto_check_can_offer_default_timings() {
        for control in [Control::Auto, Control::FatigueTest] {
            for phase in [Phase::First, Phase::Second] {
                let mut s = setup();
                s.settings.delay = 800;
                s.settings.gaps = [200, 700];
                s.settings.tracking = true;
                s.act(control);
                assert!(read_fatigue(&mut s, Some(500)));
                s.phase = phase;
                for _ in 0..2 {
                    let start = s.next.unwrap();
                    s.begin(start, 220);
                    s.drops = 2;
                    s.finish(start + Duration::from_millis(1100));
                }
                assert!(!s.default_trial && !s.confirm_m1);
                assert_eq!((s.delay(), s.gaps(), s.count()), (800, [200, 700], 0));
                if control == Control::Auto {
                    assert!(s.testing() && !s.retry);
                    assert_eq!(s.phase, Phase::First);
                    assert!(s.live.waiting());
                    assert_eq!(s.live.completed, 0);
                    assert!(read_fatigue(&mut s, Some(505)));
                    assert_eq!(s.window_ms(), 800);
                } else {
                    assert!(!s.testing());
                }
            }
        }
    }

    #[test]
    fn approval_saves_defaults_and_only_matches_a_similar_full_burst() {
        let dir = std::env::temp_dir().join(format!("mighty-m1-confirm-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let mut s = Strike::load(dir.clone());
        s.settings.delay = 775;
        s.settings.gaps = [200, 700];
        s.act(Control::Check);
        for _ in 0..2 {
            let start = s.next.unwrap();
            s.begin(start, 220);
            s.finish(start + Duration::from_secs(4));
        }
        let start = s.next.unwrap();
        s.begin(start, 220);
        for i in 1..=30 {
            s.meter.observe(220 - i as u8, i * 25);
        }
        s.finish(start + Duration::from_millis(1300));
        assert_eq!(s.delay(), 775);
        assert!(s.confirm_m1 && !s.testing());
        s.act(Control::ConfirmM1(true));
        let saved = Strike::load(dir.clone());
        assert_eq!((saved.delay(), saved.gaps()), (DEFAULT, DEFAULT_GAPS));
        fs::remove_file(&s.path).unwrap();
        fs::remove_dir(dir).unwrap();
        s.act(Control::Auto);
        s.begin(start, 220);
        s.clicks = 10;
        s.drops = 1;
        for i in 1..=12 {
            s.meter.observe(220 - i as u8, i * 25);
        }
        assert!(!s.timed_m1(Duration::from_secs(1)));
        for i in 13..=30 {
            s.meter.observe(220 - i as u8, i * 25);
        }
        assert!(!s.timed_m1(Duration::from_millis(900)));
        assert!(s.timed_m1(Duration::from_secs(1)));
        s.phase = Phase::Heavy;
        assert!(!s.timed_m1(Duration::from_secs(1)));
    }

    #[test]
    fn recovery_ignores_flicker_and_never_saves_on_timeout() {
        let mut s = setup();
        s.act(Control::Check);
        let now = Instant::now();
        s.begin(now, 220);
        for (t, px) in [
            (40, 185),
            (80, 220),
            (120, 220),
            (170, 220),
            (500, 208),
            (550, 208),
            (600, 210),
            (660, 208),
            (700, 209),
            (780, 208),
        ] {
            s.recovery.observe(px, t);
        }
        assert_eq!(s.recovery.low, 208);
        assert_eq!(s.recovery.low_ms, 500);
        assert!(!s.due(now + Duration::from_millis(4000)));
        s.finish(now + Duration::from_secs(4));
        assert!(s.suggestion.is_none());
        assert!(s.testing() && s.retry);
        assert_eq!(s.delay(), DEFAULT);
    }
    #[test]
    fn continuous_drain_then_regeneration_does_not_require_four_steps() {
        for (duration, expected) in [(400, 600), (1000, 1000), (1700, 1500)] {
            let mut c = RecoveryCheck::start(230);
            for i in 1..=10 {
                c.observe(230 - i as u8, duration * i / 10);
            }
            c.observe(220, duration + 30);
            c.observe(222, duration + 200);
            c.observe(223, duration + 240);
            assert_eq!(c.suggested(), Some(expected));
        }
    }

    #[test]
    fn trial_uses_last_click_before_each_drop() {
        let mut s = setup();
        s.act(Control::Check);
        s.suggestion = Some(1000);
        let mut now = s.next.unwrap();
        for (phase, drop_at, clicks) in [
            (Phase::First, 110, vec![0, 75]),
            (Phase::Heavy, 170, vec![0, 125]),
            (Phase::Second, 120, vec![0, 75, 150]),
        ] {
            assert_eq!(s.phase, phase);
            s.begin(now, 210);
            for ms in clicks {
                s.clicked(now + Duration::from_millis(ms));
                s.release = None;
            }
            s.meter.drops = vec![drop_at; phase.target()];
            s.drops = phase.target();
            now += Duration::from_millis(850);
            s.finish(now);
            if phase != Phase::Second {
                assert_eq!(s.next, Some(now + Duration::from_millis(50)));
                now = s.next.unwrap();
            }
        }
        assert!(!s.testing());
        assert_eq!(s.count(), 0);
        assert_eq!(s.gaps(), [175, 125]);
        s.act(Control::Gap(0, 0));
        assert_eq!(s.gaps(), [DEFAULT_GAPS[0], 125]);
    }
    #[test]
    fn incomplete_trial_keeps_previous_gaps() {
        let mut s = setup();
        s.act(Control::Check);
        s.suggestion = Some(1000);
        let now = Instant::now();
        s.begin(now, 220);
        s.drops = 4;
        s.finish(now);
        s.begin(now + Duration::from_millis(250), 200);
        s.finish(now + Duration::from_millis(1300));
        assert_eq!(s.message, "No M2 stamina drop");
        assert!(!s.testing());
        assert_eq!(s.gaps(), DEFAULT_GAPS);
        assert_eq!(Settings::parse("800 100 150 1 1").unwrap().gaps, [250, 250]);
        assert_eq!(
            Settings::parse("800 100 150 1 1 175 400").unwrap().gaps,
            [175, 400]
        );
    }

    #[test]
    fn training_taps_once_without_waiting_for_charge() {
        let mut r = Rhythm::default();
        let now = Instant::now();
        assert!(r.tap_while_training(Charge::Absent, now));
        assert!(r.waiting.is_none());
        assert!(!r.tap_while_training(Charge::Absent, now + Duration::from_secs(16)));
        assert!(!r.tap_while_training(Charge::Filling, now + Duration::from_secs(17)));
        assert!(!r.tap_while_training(Charge::Full, now + Duration::from_secs(18)));
        assert!(r.tap_while_training(Charge::Absent, now + Duration::from_secs(19)));
        assert!(r.waiting.is_none());
    }
    #[test]
    fn rhythm_waits_for_time_and_full_bar_without_retapping() {
        use RhythmAction::*;
        let mut r = Rhythm::default();
        let t = Instant::now();
        let mut check = |v, ms| r.check(v, t + Duration::from_millis(ms), true);
        assert_eq!(check(Charge::Absent, 0), Wait);
        assert_eq!(check(Charge::Absent, 50), Tap);
        assert_eq!(check(Charge::Absent, 500), Wait);
        assert_eq!(check(Charge::Filling, 3000), Wait);
        assert_eq!(check(Charge::Full, 6000), Wait);
        assert_eq!(check(Charge::Full, 7000), Wait);
        assert_eq!(check(Charge::Filling, 7100), Wait);
        assert_eq!(check(Charge::Full, 7400), Wait);
        assert_eq!(check(Charge::Full, 7600), Ready);
        assert_eq!(check(Charge::Full, 8000), Ready);
        assert_eq!(check(Charge::Filling, 9000), Wait);
        assert_eq!(check(Charge::Absent, 10000), Wait);
        assert_eq!(check(Charge::Absent, 24000), Timeout);
    }
    #[test]
    fn detects_rhythm_at_multiple_scales() {
        use crate::eat::vision::{Frame, HEIGHT, WIDTH};
        for (x, w, h) in [(327, 4, 115), (214, 12, 200), (465, 3, 72)] {
            let mut frame = Frame(vec![0; WIDTH * HEIGHT]);
            assert_eq!(rhythm_charge(&frame), Charge::Absent);
            for y in 0..h {
                if y % 33 > 29 {
                    continue;
                }
                let at = (y + 275) * WIDTH + x;
                frame.0[at..at + w].fill(if y < h / 2 { 0x577e6e } else { 0x976cb6 });
            }
            assert_eq!(rhythm_charge(&frame), Charge::Filling);
            for px in &mut frame.0 {
                if *px == 0x577e6e {
                    *px = 0x976cb6;
                }
            }
            assert_eq!(rhythm_charge(&frame), Charge::Full);
        }
    }

    #[test]
    fn feature_flags_and_typed_gaps() {
        let mut s = setup();
        assert_eq!(
            Settings::parse("1025 0 0 0 2 250 250").unwrap().features,
            [false, false]
        );
        assert_eq!(
            Settings::parse("1025 0 0 0 2 250 250 1 0")
                .unwrap()
                .features,
            [true, false]
        );
        for i in 1..=2 {
            s.act(Control::Edit(i));
            for key in [VK_3, VK_7, VK_5, VK_RETURN] {
                s.key(key);
            }
        }
        assert_eq!(s.gaps(), [375, 375]);
    }
}
