//! Treadmill training. A level is chosen only from a complete, stable menu.
mod grind;
mod rates;
#[cfg(test)]
mod tests;
mod vision;
pub use grind::Pacing;
use grind::{Grind, Settings, StationSpots};
use rates::{Activity, Readings, Tracker};

use crate::{
    HWND,
    eat::{vision::Point, windows},
    lift::vision::{Cash, Timer},
    recording::{capture::Capture, desktop},
    stats::Stats,
};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};
use vision::{Menu, Page, Prompt, View};

const MAX_LEVEL: u8 = 5;
const ONE_RUN_MS: u64 = 60_000;
const REENTER_MS: u64 = 56;
pub fn profiles(dir: &Path) -> [(u8, Pacing); 2] {
    Settings::load(dir).map(|s| (s.level, s.pacing))
}
impl Pacing {
    fn ready(self, v: View) -> bool {
        !self.checks() || v.full()
    }
}
fn choose(level: u8, best: u8) -> Result<u8, &'static str> {
    match (level, best) {
        (_, 0) => Err("All treadmill levels are locked"),
        (0, n) => Ok(n),
        (n, b) if n <= b => Ok(n),
        _ => Err("Selected treadmill level is locked"),
    }
}

pub fn preview(
    frame: &crate::eat::vision::Frame,
    mode: usize,
    (setting, pacing): (u8, Pacing),
) -> String {
    let bytes: Vec<u8> = frame.0.iter().flat_map(|p| p.to_le_bytes()).collect();
    let v = vision::read_frame(&bytes, None, pacing.checks());
    if let Some(menu) = v.menu {
        if !pacing.ready(v) {
            return "Waiting for full stamina".into();
        }
        return match menu.page {
            Page::Focus => {
                let (x, y) = menu.focus(mode);
                let [(a, b), (c, d)] = StationSpots::focus_ranges(x);
                format!(
                    "Choose {} at random x {a}-{b} or {c}-{d}, y {y}",
                    stat(mode)
                )
            }
            Page::Levels(best) => match choose(setting, best) {
                Ok(n) => format!("Level {n} at {:?}", menu.level(n)),
                Err(reason) => reason.into(),
            },
        };
    }
    if let Some(p) = v.key {
        return format!("WASD prompt {} at {:?}", p.key as char, p.center);
    }
    if let Some(p) = v.hand {
        return format!("Green hand at {p:?}");
    }
    if v.leave {
        "Waiting for treadmill prompt".into()
    } else if !pacing.ready(v) {
        "Waiting for full stamina".into()
    } else {
        "Treadmill face x340–464, y216".into()
    }
}

fn stat(mode: usize) -> &'static str {
    if mode == 5 {
        "Stamina"
    } else {
        "Running Speed"
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Approach,
    Focus(Menu),
    Level(Menu, u8),
    Hand(Point),
    Leave(Menu),
    Press(u8),
    Eat,
}
impl Command {
    fn point(self, mode: usize) -> Option<Point> {
        Some(match self {
            Self::Focus(m) => m.focus(mode),
            Self::Level(m, n) => m.level(n),
            Self::Hand(p) => p,
            Self::Leave(m) => m.leave(),
            _ => return None,
        })
    }
    fn visible(self, v: View, low: bool, pacing: Pacing) -> bool {
        match self {
            Self::Approach => v.on_floor() && pacing.ready(v) && !low,
            Self::Focus(menu) | Self::Level(menu, _) => {
                v.menu == Some(menu) && pacing.ready(v) && v.hunger.is_some() && !low
            }
            Self::Leave(menu) => v.menu == Some(menu) && low,
            Self::Hand((x, y)) => v
                .hand
                .is_some_and(|(a, b)| x.abs_diff(a) <= 5 && y.abs_diff(b) <= 5),
            _ => false,
        }
    }
}
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    #[default]
    Approach,
    Focus,
    Levels,
    Hand,
    Playing,
    Leaving,
}
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum Rest {
    #[default]
    Ready,
    Waiting(Option<u8>),
}

#[derive(Default)]
struct Session {
    settings: Settings,
    grind: Grind,
    rates: Tracker,
    next_station: u64,
    single_since: Option<u64>,
    absent_since: Option<u64>,
    phase: Phase,
    rest: Rest,
    since: u64,
    due: u64,
    candidate: Option<Command>,
    tries: u8,
    level: Option<u8>,
    before: Option<Cash>,
    charged: bool,
    rounds: u32,
    presses: u32,
    last: Option<Prompt>,
    last_seen: u64,
    late: bool,
    saw_leave: bool,
    ended: Option<u64>,
}
type Decision = Result<Option<Command>, &'static str>;

impl Session {
    fn enter(&mut self, phase: Phase, now: u64) {
        self.phase = phase;
        self.since = now;
        self.due = now;
        self.candidate = None;
        self.tries = 0;
    }
    fn watch_wallet(&mut self, v: View) {
        if let (Some(before), Some(after)) = (self.before, v.cash) {
            self.charged |= before.changed(after);
        }
    }
    fn press(&mut self, key: Option<Prompt>, now: u64) -> Option<Command> {
        let waiting = self.grind.waiting(now - self.since);
        if let Some(p) = key {
            let same = self.last.is_some_and(|old| old.same_tile(p));
            self.last_seen = now;
            self.ended = None;
            self.absent_since = None;
            if !same && !waiting {
                self.last = Some(p);
                self.grind.pressed(now);
                self.presses += 1;
                return Some(Command::Press(p.key));
            }
        } else if now - *self.absent_since.get_or_insert(now) >= 28 {
            self.last = None;
        }
        None
    }
    fn click(&mut self, c: Command, now: u64) -> Decision {
        let (phase, wait, attempts, reason) = match c {
            Command::Approach => (Phase::Approach, 400, 6, "Move closer to the treadmill"),
            Command::Focus(_) => (Phase::Focus, 480, 5, "Stat choice did not open levels"),
            Command::Level(_, _) => (Phase::Levels, 1450, 2, "Check treadmill level and cash"),
            Command::Hand(_) => (Phase::Hand, 250, 6, "Start hand did not respond"),
            Command::Leave(_) => (Phase::Leaving, 650, 3, "Leave the treadmill to eat"),
            _ => unreachable!(),
        };
        if self.phase != phase {
            self.enter(phase, now);
        }
        if self.candidate != Some(c) {
            self.candidate = Some(c);
            return Ok(None);
        }
        if now < self.due {
            return Ok(None);
        }
        if self.tries >= attempts {
            return Err(reason);
        }
        self.tries += 1;
        self.due = now + wait;
        self.candidate = None;
        Ok(Some(c))
    }
    // Only evaluated on wide frames, after any new key has had priority.
    fn get_up(&mut self, v: View, low: bool, now: u64) -> bool {
        if self.phase != Phase::Playing
            || v.menu.is_some()
            || v.hand.is_some()
            || low
            || v.hunger.is_none()
            || v.timer == Some(Timer::Double)
            || now < self.next_station
            || self.presses == 0
            || (now - self.since < 55_000 && !self.single_since.is_some_and(|t| now - t >= 5_000))
        {
            return false;
        }
        self.next_station = now + REENTER_MS;
        true
    }
    fn sample_run(&mut self, now: u64, px: Option<u8>) {
        if !self.settings.pacing.checks() {
            return;
        }
        let elapsed = now - self.since;
        let waiting = elapsed < self.grind.deadline_ms;
        let activity = if waiting {
            Activity::Waiting
        } else {
            Activity::Running
        };
        let slope = self.rates.observe(activity, now, px);
        if self.settings.pacing != Pacing::Optimal {
            return;
        }
        let Some(level) = self.level else {
            return;
        };
        let index = usize::from(level - 1);
        if waiting {
            if let (Some(rate), Some(stamina)) = (slope, px) {
                if rate < 0 {
                    // Waiting spends stamina on this treadmill. Stop skipping
                    // prompts immediately and remember it for this level.
                    self.settings.drains_idle |= 1 << index;
                    self.settings.waits[index] = 0;
                    self.grind.start(0);
                    self.rates.start_round();
                } else {
                    self.grind.adjust_recovery(elapsed, stamina, rate as u16);
                }
            }
            return;
        }
        if self.settings.drains_idle & (1 << index) != 0 || self.grind.measured {
            return;
        }
        let fallback = self.grind.observe(now, px);
        if self.grind.measured {
            self.rates.freeze_drain();
            if let Some(seconds) = fallback {
                // Near-empty is a few pixels above zero. A reliable slope
                // distinguishes an exact 60-second run from an early stop.
                self.settings.waits[index] = self
                    .rate_wait()
                    .unwrap_or(seconds.max(self.grind.wait_seconds));
            }
        }
    }
    fn rate_wait(&self) -> Option<u8> {
        let duration = self.rates.capacity_ms()?;
        if duration <= 30_000 {
            return None;
        }
        Some(((ONE_RUN_MS.saturating_sub(duration) + 500) / 1000) as u8)
    }
    fn finish(&mut self, now: u64) {
        // A stronger character may need less delay on the next round.
        if self.settings.pacing == Pacing::Optimal
            && !self.grind.measured
            && self.grind.wait_seconds > 0
            && let Some(n) = self.level
            && let Some(seconds) = self.rate_wait()
        {
            let wait = &mut self.settings.waits[usize::from(n - 1)];
            *wait = (*wait).min(seconds);
        }
        *self = Self {
            settings: self.settings,
            rounds: self.rounds + 1,
            since: now,
            rates: std::mem::take(&mut self.rates),
            ..Self::default()
        };
    }
    fn play(&mut self, v: View, now: u64) -> Decision {
        let elapsed = now - self.since;
        if elapsed > ONE_RUN_MS + 15_000 {
            return Err("Treadmill timer did not finish");
        }
        self.saw_leave |= v.leave && v.menu.is_none();
        match v.timer {
            Some(Timer::Single) => {
                self.single_since.get_or_insert(now);
            }
            Some(Timer::Double) => self.single_since = None,
            None => {}
        }
        self.late = self.single_since.is_some();
        if v.menu.is_none() && !(self.saw_leave && v.on_floor()) {
            self.sample_run(now, v.stamina);
        }
        let key = self.press(v.key, now);
        if v.key.is_some() {
            return Ok(key);
        }
        let off = v.on_floor() || v.menu.is_some();
        let near_end = self.late || elapsed >= ONE_RUN_MS - 6500;
        // A missed scan, animation gap or a blank window must never pay
        // for another round. Some HUDs have no visible countdown.
        if off && near_end && (self.saw_leave || v.menu.is_some() || elapsed >= ONE_RUN_MS) {
            let first = *self.ended.get_or_insert(now);
            let settle = if self.saw_leave || v.menu.is_some() {
                350
            } else {
                1400
            };
            if now - first >= settle {
                self.finish(now);
            }
            return Ok(None);
        }
        self.ended = None;
        if v.menu.is_some() && !near_end {
            return Err("Treadmill ended early");
        }
        if self.grind.remaining == 0
            && now - self.last_seen.max(self.since + self.grind.deadline_ms) > 10_000
        {
            return Err("WASD prompts stopped");
        }
        Ok(None)
    }
    fn step(&mut self, v: View, low: bool, now: u64) -> Decision {
        if self.phase == Phase::Playing {
            return self.play(v, now);
        }
        self.watch_wallet(v);
        if self.rest == Rest::Ready && now - self.since > 9_000 {
            return Err(match self.phase {
                Phase::Hand => "No WASD prompt. Check treadmill",
                Phase::Levels if self.charged => "Cash changed. Check the treadmill",
                Phase::Levels => "No start hand. Check level and cash",
                Phase::Leaving => "Leave the treadmill to eat",
                Phase::Focus => "Stat menu changed. Check the treadmill",
                Phase::Approach if v.leave => "Cannot read treadmill buttons",
                _ => "Treadmill menu not found",
            });
        }
        // The hand or countdown may already be open on startup. Never
        // interrupt a paid round for hunger or a partial stamina reading.
        if v.key.is_some() || v.timer.is_some() {
            if self.phase == Phase::Hand || (v.key.is_some() && v.leave && v.timer.is_some()) {
                self.rest = Rest::Ready;
                self.enter(Phase::Playing, now);
                self.grind.start(self.settings.wait(self.level));
                self.rates.start_round();
                self.last_seen = now;
                return self.play(v, now);
            }
            return Ok(None);
        }
        if let Some(point) = v.hand {
            self.rest = Rest::Ready;
            return self.click(Command::Hand(point), now);
        }
        if self.phase == Phase::Hand || self.charged {
            self.candidate = None;
            return Ok(None);
        }
        if self.settings.pacing.checks() {
            self.rates.observe(Activity::Recovery, now, v.stamina);
        }
        if self.phase == Phase::Levels && self.tries > 0 {
            // A level click may incur a fee. Only retry when the very same
            // menu returns and an unchanged balance can be confirmed.
            if let Some(
                menu @ Menu {
                    page: Page::Levels(best),
                    ..
                },
            ) = v.menu
                && self.before.is_some()
                && v.cash.is_some()
                && !low
                && self.settings.pacing.ready(v)
                && v.hunger.is_some()
                && Some(choose(self.settings.level, best)?) == self.level
            {
                return self.click(Command::Level(menu, self.level.unwrap()), now);
            }
            self.candidate = None;
            return Ok(None);
        }
        if self.phase == Phase::Leaving && v.on_floor() {
            self.enter(Phase::Approach, now);
        }
        if v.menu.is_none() && (!v.on_floor() || self.phase != Phase::Approach) {
            self.candidate = None;
            return Ok(None);
        }
        if low {
            self.rest = Rest::Ready;
            if let Some(menu) = v.menu {
                return self.click(Command::Leave(menu), now);
            }
            self.candidate = None;
            return Ok(Some(Command::Eat));
        }
        if !self.settings.pacing.ready(v) {
            self.rest = Rest::Waiting(v.stamina);
            self.candidate = None;
            self.since = now;
            return Ok(None);
        }
        if self.rest != Rest::Ready {
            self.rest = Rest::Ready;
            self.since = now;
        }
        if v.hunger.is_none() {
            self.candidate = None;
            return Ok(None);
        }
        match v.menu {
            Some(
                m @ Menu {
                    page: Page::Focus, ..
                },
            ) => self.click(Command::Focus(m), now),
            Some(
                m @ Menu {
                    page: Page::Levels(best),
                    ..
                },
            ) => {
                let level = choose(self.settings.level, best)?;
                let act = self.click(Command::Level(m, level), now)?;
                if act.is_some() {
                    self.before = v.cash;
                    self.level = Some(level);
                }
                Ok(act)
            }
            None => self.click(Command::Approach, now),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Level(u8),
    Pacing(Pacing),
    Reset,
}
#[derive(Default)]
pub struct Treadmill {
    dir: PathBuf,
    prefs: [Settings; 2],
    speed_selected: bool,
    recent: [Readings; 2],
    spots: StationSpots,
    station_aim: Point,
    mode: usize,
    started: Option<Instant>,
    session: Session,
    capture: Capture,
    desktop: desktop::Stream,
    next_full: u64,
    input: Option<(Command, windows::Pending)>,
    message: &'static str,
    pub eating: bool,
}

impl Treadmill {
    pub fn load(dir: PathBuf) -> Self {
        Self {
            prefs: Settings::load(&dir),
            speed_selected: std::fs::read_to_string(dir.join("treadmill-stat.txt"))
                .is_ok_and(|v| v.trim() == "speed"),
            dir,
            ..Self::default()
        }
    }
    pub fn selected_stat(&self) -> usize {
        if self.speed_selected { 6 } else { 5 }
    }
    pub fn select_stat(&mut self, mode: usize) {
        if self.started.is_some() || !matches!(mode, 5 | 6) || mode == self.selected_stat() {
            return;
        }
        self.speed_selected = mode == 6;
        let value = if self.speed_selected {
            "speed"
        } else {
            "stamina"
        };
        if std::fs::create_dir_all(&self.dir)
            .and_then(|_| std::fs::write(self.dir.join("treadmill-stat.txt"), value))
            .is_err()
        {
            self.mode = mode;
            self.message = "Could not save the treadmill stat";
        }
    }
    pub fn preference(&self, mode: usize) -> u8 {
        self.prefs[mode - 5].level
    }
    pub fn pacing(&self, mode: usize) -> Pacing {
        self.prefs[mode - 5].pacing
    }
    pub fn rate_labels(&self, mode: usize) -> [String; 2] {
        if !self.pacing(mode).checks() {
            return ["Off".into(), "Off".into()];
        }
        let r = self.recent[mode - 5];
        [r.drain, r.regen]
            .map(|v| v.map_or_else(|| "—".into(), |n| format!("{:.2}%/s", f64::from(n) / 100.)))
    }
    pub fn has_timing(&self, mode: usize) -> bool {
        self.prefs[mode - 5].has_timing()
    }
    pub fn saved_timing(&self, mode: usize) -> Option<String> {
        let prefs = self.prefs[mode - 5];
        let level = if prefs.level == 0 {
            (0..prefs.waits.len())
                .rfind(|&k| prefs.waits[k] > 0 || prefs.drains_idle & (1 << k) != 0)?
                + 1
        } else {
            prefs.level as usize
        };
        if prefs.drains_idle & (1 << (level - 1)) != 0 {
            return Some(format!("L{level}  ·  No wait"));
        }
        let seconds = prefs.waits[level - 1];
        let status = if prefs.pacing == Pacing::Optimal {
            "wait"
        } else {
            "saved"
        };
        (seconds > 0).then(|| format!("L{level}  ·  {seconds}s {status}"))
    }
    fn save(&mut self) {
        if Settings::save(&self.dir, self.prefs).is_err() {
            self.message = "Could not save treadmill settings";
        }
    }
    pub fn configure(&mut self, mode: usize, change: Change) {
        if !matches!(mode, 5 | 6) || self.started.is_some() {
            return;
        }
        let pref = &mut self.prefs[mode - 5];
        match change {
            Change::Level(n) if n <= MAX_LEVEL => pref.level = n,
            Change::Level(_) => return,
            Change::Pacing(pacing) => pref.pacing = pacing,
            Change::Reset => {
                pref.clear_timing();
                self.recent[mode - 5] = Readings::default();
            }
        }
        self.mode = mode;
        self.message = "";
        self.save();
    }
    pub fn mode(&self) -> Option<usize> {
        self.started.map(|_| self.mode)
    }
    pub fn result(&self, mode: usize) -> Option<String> {
        (mode == self.mode && !self.message.is_empty())
            .then(|| format!("{}  ·  {} rounds", self.message, self.session.rounds))
    }
    pub fn start(&mut self, mode: usize) {
        debug_assert!(matches!(mode, 5 | 6));
        self.stop("");
        self.session = Session {
            settings: self.prefs[mode - 5],
            ..Default::default()
        };
        self.recent[mode - 5] = Readings::default();
        self.mode = mode;
        self.next_full = 0;
        self.started = Some(Instant::now());
    }
    pub fn stop(&mut self, message: &'static str) {
        // Dropping Pending also releases a held WASD key or mouse button.
        self.input = None;
        self.started = None;
        self.desktop = desktop::Stream::default();
        self.eating = false;
        self.message = message;
    }
    pub fn starting(&self) -> bool {
        self.started.is_some_and(|s| s.elapsed().as_millis() < 350)
            && self.input.is_none()
            && self.session.phase == Phase::Approach
            && self.session.tries == 0
            && !self.eating
    }
    pub fn display_state(&self) -> impl PartialEq + use<> {
        let s = &self.session;
        (
            self.mode(),
            s.phase,
            s.level,
            s.tries,
            s.rest,
            s.rounds,
            s.presses,
            s.grind.remaining,
            s.rates.values,
            self.eating,
        )
    }
    pub fn labels(&self) -> (String, String) {
        let s = &self.session;
        let rates = s.rates.values;
        let measured = s.settings.pacing.checks();
        let pct = rates
            .percent
            .map_or_else(|| "—".into(), |p| format!("{p}%"));
        let signed = |value: Option<u16>, sign: &str| {
            value.map_or_else(
                || "—".into(),
                |r| format!("{sign}{:.1}%/s", f64::from(r) / 100.),
            )
        };
        if s.phase == Phase::Playing && measured {
            let identity = s.level.map_or_else(
                || stat(self.mode).to_owned(),
                |n| format!("{} · L{n}", stat(self.mode)),
            );
            let title = if s.grind.remaining > 0 {
                format!("Wait {}s  ·  {pct} stamina", s.grind.remaining)
            } else {
                format!("{identity}  ·  {pct}")
            };
            let line = if s.settings.wait(s.level) > s.grind.wait_seconds {
                format!(
                    "{} keys  ·  Next wait {}s",
                    s.presses,
                    s.settings.wait(s.level)
                )
            } else {
                format!(
                    "R{} · {} keys · {} · {}",
                    s.rounds + 1,
                    s.presses,
                    signed(rates.drain, "−"),
                    signed(rates.regen, "+")
                )
            };
            return (title, line);
        }
        if let Rest::Waiting(Some(px)) = s.rest
            && let Some(seconds) = rates.refill_seconds(px)
        {
            return (
                format!("Refilling stamina  ·  {pct}"),
                format!("{}  ·  ~{seconds}s to full", signed(rates.regen, "+")),
            );
        }
        let title = match s.rest {
            Rest::Waiting(Some(px)) => {
                format!("Refilling stamina  ·  {}%", u16::from(px) * 100 / 232)
            }
            Rest::Waiting(None) => "Waiting for stamina bar".into(),
            Rest::Ready => match s.phase {
                Phase::Approach => "Finding treadmill".into(),
                Phase::Focus => format!("Choosing {}", stat(self.mode)),
                Phase::Levels => s.level.map_or_else(
                    || "Checking levels".into(),
                    |n| format!("Selecting level {n}"),
                ),
                Phase::Hand => "Starting treadmill".into(),
                Phase::Leaving => "Leaving to eat".into(),
                Phase::Playing => s.level.map_or_else(
                    || stat(self.mode).into(),
                    |n| format!("{}  ·  Level {n}", stat(self.mode)),
                ),
            },
        };
        (title, format!("{} rounds  ·  {} keys", s.rounds, s.presses))
    }
    pub fn interval_ms(&self) -> Option<i32> {
        self.started?;
        if self.eating {
            return None;
        }
        Some(if self.session.grind.remaining > 1 {
            60
        } else if self.session.phase == Phase::Playing {
            6
        } else if self.input.is_some() {
            8
        } else if self.session.rest != Rest::Ready {
            60
        } else {
            16
        })
    }
    fn menu_target(&mut self, cmd: Command) -> Point {
        let center = cmd.point(self.mode).expect("station command");
        self.station_aim = if matches!(cmd, Command::Focus(_)) {
            self.spots.focus(center)
        } else {
            center
        };
        self.station_aim
    }
    fn press(&mut self, game: HWND, cmd: Command) {
        let Command::Press(key) = cmd else {
            unreachable!()
        };
        if let Some(input) = windows::Pending::treadmill_key(game, key) {
            self.input = Some((cmd, input));
        } else {
            self.stop("WASD blocked. Release keys and restart");
        }
    }
    // Called for ordinary key-up, mouse-up and the last aim check. An
    // outstanding release is polled even if the captured menu just changed.
    fn poll(&mut self, game: HWND) -> bool {
        let Some((_, input)) = &mut self.input else {
            return true;
        };
        match input.poll(game) {
            Some(true) => {
                self.input = None;
                true
            }
            Some(false) => {
                self.stop("Input blocked. Check Roblox focus");
                false
            }
            None => false,
        }
    }
    fn food(&mut self, game: HWND, eat: &mut crate::eat::AutoEat, stats: &mut Stats, now: u64) {
        eat.tick(game, stats, Some(self.mode));
        if let Some(reason) = eat.stop_reason() {
            self.stop(reason);
        } else {
            self.eating = eat.busy();
            self.session.since = now;
        }
    }
    pub fn tick(
        &mut self,
        game: HWND,
        eat: &mut crate::eat::AutoEat,
        stats: &mut Stats,
        combat: &mut crate::combat::Combat,
    ) {
        let Some(start) = self.started else {
            return;
        };
        let now = start.elapsed().as_millis() as u64;
        if now < 48 {
            return;
        }
        if !crate::dimensions(game).is_ok_and(|d| d.0 == crate::FALLBACK) {
            self.stop("Restore Roblox to 800 × 599");
            return;
        }
        if self.eating {
            if combat.tick(game, true, true) {
                self.stop("Combat interrupted training");
                return;
            }
            self.food(game, eat, stats, now);
            return;
        }
        if self
            .input
            .as_ref()
            .is_some_and(|(_, p)| !p.aiming_at_station())
            && !self.poll(game)
        {
            return;
        }
        let playing = self.session.phase == Phase::Playing;
        if matches!(
            self.session.phase,
            Phase::Levels | Phase::Hand | Phase::Playing
        ) {
            self.desktop.prepare(game);
        }
        // A narrow live strip covers the prompt lane. Periodically widen
        // for displaced tiles, combat, the timer and the return to the floor.
        if playing
            && self.session.grind.remaining <= 1
            && now < self.next_full
            && !combat.lift_scan_due()
        {
            let area = vision::STRIP;
            let last = self.session.last;
            let sample = match &mut self.desktop {
                desktop::Stream::Active(dx) => match dx.read(game, area) {
                    Some(desktop::Sample::Pixels(p)) => Some(vision::prompt(p, area, last)),
                    Some(desktop::Sample::Unchanged) => return,
                    None => {
                        self.desktop = desktop::Stream::Unavailable;
                        None
                    }
                },
                _ => None,
            }
            .or_else(|| {
                self.capture
                    .client_region(game, area)
                    .map(|b| vision::prompt(b, area, last))
            });
            if let Some(key) = sample {
                // A tile outside the strip cannot be considered gone until
                // another wide sample covers its actual position.
                let in_lane = last.is_none_or(|p| vision::in_lane(p.center));
                if (in_lane || key.is_some())
                    && let Some(cmd) = self.session.press(key, now)
                {
                    self.press(game, cmd);
                }
                return;
            }
        }
        let Some(pixels) = self.capture.exact_frame(game) else {
            self.stop("Could not capture Roblox");
            return;
        };
        let now = start.elapsed().as_millis() as u64;
        self.next_full = now
            + if playing && (now - self.session.since >= 54_000 || self.session.late) {
                REENTER_MS
            } else {
                82
            };
        if combat.tick_on_lift(game, pixels) {
            self.stop("Combat interrupted training");
            return;
        }
        let pacing = self.session.settings.pacing;
        let v = vision::read_frame(pixels, self.session.last, pacing.checks());
        let low = eat.config.enabled[self.mode] && v.hunger.is_some_and(|p| p <= eat.config.low);
        if let Some((cmd, input)) = &self.input {
            self.session.watch_wallet(v);
            if !cmd.visible(v, low, pacing)
                || (self.session.charged && matches!(cmd, Command::Level(..)))
            {
                let level = matches!(cmd, Command::Level(..));
                self.input = None;
                // No button was pressed yet, so the previous decision may
                // be safely discarded, including its payment snapshot.
                if level && !self.session.charged && self.session.tries == 1 {
                    self.session.before = None;
                    self.session.level = None;
                    self.session.tries = 0;
                }
                return;
            }
            // Recheck the exact point chosen at the start of this aim.
            // Rerolling here would invalidate our own pending click.
            let (x, y) = self.station_aim;
            let mut spot = windows_sys::Win32::Foundation::POINT { x, y };
            if unsafe { windows_sys::Win32::Graphics::Gdi::ClientToScreen(game, &mut spot) } == 0
                || !input.aimed_at(spot)
            {
                self.stop("Roblox moved. Restart treadmill");
                return;
            }
            self.poll(game);
            return;
        }
        let action = self.session.step(v, low, now);
        self.recent[self.mode - 5] = self.session.rates.values;
        let get_up = action == Ok(None) && self.session.get_up(v, low, now);
        if (matches!(action, Ok(Some(Command::Eat | Command::Approach)))
            || (get_up && v.on_floor()))
            && crate::eat::vision::Frame::from_bgra(pixels)
                .hotbar_view()
                .inventory
        {
            self.stop("Close inventory first");
            return;
        }
        if self.prefs[self.mode - 5] != self.session.settings {
            self.prefs[self.mode - 5] = self.session.settings;
            self.save();
        }
        let cmd = match action {
            Err(reason) => {
                self.stop(reason);
                return;
            }
            Ok(None) if get_up => Command::Approach,
            Ok(None) => return,
            Ok(Some(cmd)) => cmd,
        };
        match cmd {
            Command::Approach => {
                if let Some(input) = windows::Pending::fast_station(game, self.spots.next()) {
                    self.input = Some((cmd, input));
                } else {
                    self.stop("Treadmill click blocked. Check focus");
                }
            }
            Command::Press(_) => self.press(game, cmd),
            Command::Eat => self.food(game, eat, stats, now),
            _ => {
                let point = self.menu_target(cmd);
                if let Some(input) = windows::Pending::station(game, point) {
                    self.input = Some((cmd, input));
                } else {
                    self.stop("Treadmill click blocked. Check focus");
                }
            }
        }
    }
}
