//! Bench Press and Barbell Squat share the station menu and timed lifting game.
use crate::recording::desktop;
mod options;
#[cfg(test)]
mod tests;
pub(crate) mod vision;
pub use options::Options;

use crate::{
    FALLBACK, HWND, dimensions,
    eat::{AutoEat, vision::Point, windows},
    recording::capture::{Area, Capture},
    stats::Stats,
};
use std::time::Instant;
use vision::{Cash, LEVELS, Screen, Timer, View};
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::ClientToScreen,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

// Empty space below the last requirement and above Leave, in client pixels.
const GET_UP: Point = (400, 415);
const REENTER_MS: u64 = 56;
const CONFIRM_END_MS: u64 = 96;
const RETRY_TARGET_MS: u64 = 40;
// Recheck the margins before a stationary circle is due for a retry.
const WIDE_INTERVAL_MS: u64 = 24;
const RETRY_HAND_MS: u64 = 144;
const RETRY_STATION_MS: u64 = 280;
const HAND_ATTEMPTS: u8 = 8;
const STATION_ATTEMPTS: u8 = 7;
const WEIGHT_ATTEMPTS: u8 = 3;
const WEIGHT_RECHECK_MS: u64 = 1_050;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Click {
    Station,
    Level(u8),
    Hand(Point),
    Target(Point),
}
impl Click {
    fn point(self) -> Point {
        match self {
            Self::Station => GET_UP,
            Self::Level(level) => (400, LEVELS[usize::from(level - 1)]),
            Self::Hand(p) | Self::Target(p) => p,
        }
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq)]
enum Phase {
    #[default]
    Approach,
    Selecting,
    WaitingHand,
    Starting,
    Playing,
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
enum Recovery {
    #[default]
    Ready,
    Waiting(Option<u8>),
}

// Time is in monotonic milliseconds since Start Auto. Keep recognition and
// scheduling independent from Win32 so recorded frames can drive the same loop.
#[derive(Default)]
struct Session {
    phase: Phase,
    options: Options,
    since: u64,
    due: u64,
    tries: u8,
    candidate: Option<u8>,
    level: Option<u8>,
    initial_cash: Option<Cash>,
    paid: bool,
    single_since: Option<u64>,
    missing_since: Option<u64>,
    previous: Option<(Point, u64)>,
    fading: Option<(Point, u64)>,
    next_station: u64,
    rounds: u32,
    targets: u32,
    late: bool,
    recovery: Recovery,
}

impl Session {
    fn enter(&mut self, phase: Phase, now: u64) {
        self.phase = phase;
        self.since = now;
        self.due = now;
        self.tries = 0;
        self.candidate = None;
        self.missing_since = None;
    }

    fn see_payment(&mut self, view: View) {
        if self.phase == Phase::Selecting
            && let (Some(before), Some(current)) = (self.initial_cash, view.cash)
        {
            self.paid |= before.changed(current);
        }
    }
    fn select(&mut self, level: u8, now: u64) -> Result<Option<Click>, &'static str> {
        if self.tries >= WEIGHT_ATTEMPTS {
            return Err("Weight unchanged after 3 tries. Check $100 and station");
        }
        self.tries += 1;
        self.candidate = None;
        self.due = now + WEIGHT_RECHECK_MS;
        Ok(Some(Click::Level(level)))
    }

    fn read(&self, screen: &Screen<'_>, now: u64) -> View {
        if self.phase != Phase::Playing {
            return screen.read(false);
        }
        let previous = self.previous.map(|(p, _)| p);
        let fading = self.fading.filter(|(_, t)| now - *t < 112).map(|(p, _)| p);
        screen.read_playing(previous, fading)
    }
    fn wait_for_refill(&mut self, v: View, now: u64) -> bool {
        // Recheck every frame through the final paid click. Never suspend a
        // minigame already underway or time out a station while recovering.
        let restart = self.rounds > 0
            && match self.phase {
                Phase::Approach => v.hand.is_some() || (v.timer.is_none() && v.target.is_none()),
                Phase::Selecting => v.menu.is_some() && !self.paid,
                _ => false,
            };
        if restart && !v.full_stamina() {
            self.recovery = Recovery::Waiting(v.stamina);
            self.since = now;
            self.candidate = None;
            self.missing_since = None;
            return true;
        }
        if self.recovery != Recovery::Ready {
            self.since = now;
        }
        self.recovery = Recovery::Ready;
        false
    }
    fn can_eat_while_recovering(&self, v: View, now: u64) -> bool {
        self.phase == Phase::Approach
            && self.recovery != Recovery::Ready
            && !v.leave
            && v.menu.is_none()
            && v.hand.is_none()
            && now >= self.due
    }
    fn step(&mut self, v: View, now: u64) -> Result<Option<Click>, &'static str> {
        if self.phase == Phase::Playing {
            if now - self.since > 75_000 {
                return Err("Timer stuck. Check the station");
            }
            if v.menu.is_some() || !v.leave {
                // Don't call a missing frame a finished round or pay again if
                // the station vanished unexpectedly in the middle of a game.
                self.previous = None;
                let missing = *self.missing_since.get_or_insert(now);
                if now - missing < CONFIRM_END_MS {
                    // Keep the gap taps going through the first unseated frame.
                    // Confirmation is required before a new paid selection.
                    if !self.options.protein
                        && self.late
                        && v.full_stamina()
                        && v.menu.is_none()
                        && now >= self.next_station
                    {
                        self.next_station = now + REENTER_MS;
                        return Ok(Some(Click::Station));
                    }
                    return Ok(None);
                }
                if !self.late && now - self.since < 50_000 && self.single_since.is_none() {
                    return Err("Round ended early. Check the station");
                }
                let rounds = self.rounds + 1;
                *self = Self {
                    rounds,
                    options: self.options,
                    since: now,
                    due: self.next_station,
                    ..Self::default()
                };
                if self.options.protein {
                    return Ok(None);
                }
            } else {
                self.missing_since = None;
            }
        }

        if self.phase != Phase::Playing {
            self.see_payment(v);
            if self.wait_for_refill(v, now) {
                return Ok(None);
            }
            if self.phase == Phase::Approach && now - self.since > 6_000 {
                return Err("Could not read the station");
            }
            if v.hand.is_none() && (v.timer.is_some() || (v.leave && v.target.is_some())) {
                self.enter(Phase::Playing, now);
            } else if let Some(point) = v.hand {
                if self.phase != Phase::Starting {
                    self.enter(Phase::Starting, now);
                }
                if now < self.due {
                    return Ok(None);
                }
                if self.tries >= HAND_ATTEMPTS {
                    return Err("Start hand did not respond");
                }
                self.tries += 1;
                self.due = now + RETRY_HAND_MS;
                return Ok(Some(Click::Hand(point)));
            } else if self.phase == Phase::Selecting {
                if now - self.since > 7_000 {
                    return Err(if self.paid {
                        "Cash changed. Check the station"
                    } else {
                        "Weight menu unclear. Check the station"
                    });
                }
                if let Some(available) = v.menu {
                    let level = self.options.choose(available)?;
                    self.missing_since = None;
                    if self.level != Some(level) {
                        return Err("Weight changed. Check the station");
                    }
                    if self.paid {
                        return Ok(None);
                    }
                    // A repeat needs fresh matching frames after the last click.
                    let stable = self.candidate == Some(level);
                    self.candidate = Some(level);
                    if stable && now >= self.due {
                        return self.select(level, now);
                    }
                } else {
                    self.candidate = None;
                    if now - *self.missing_since.get_or_insert(now) >= 120 {
                        self.enter(Phase::WaitingHand, now);
                    }
                }
                return Ok(None);
            } else if self.phase != Phase::Approach {
                // Once the menu clears we never buy again in the same round.
                return if now - self.since > 6_000 {
                    Err("No lifting prompt. Check the station")
                } else {
                    Ok(None)
                };
            } else if let Some(level) = v.menu {
                if self.candidate != Some(level) {
                    self.candidate = Some(level);
                    return Ok(None);
                }
                let level = self.options.choose(level)?;
                if v.cash.is_some_and(|cash| cash.short()) {
                    return Err("Need $100 for this station");
                }
                self.enter(Phase::Selecting, now);
                self.level = Some(level);
                self.initial_cash = v.cash;
                return self.select(level, now);
            } else {
                self.candidate = None;
                if v.leave || now < self.due {
                    return Ok(None);
                }
                if self.tries >= STATION_ATTEMPTS {
                    return Err("Move closer to the station");
                }
                self.tries += 1;
                self.due = now + RETRY_STATION_MS;
                return Ok(Some(Click::Station));
            }
        }

        // The visible countdown begins at 59. A one-digit timer starts at 9.
        // Keep a clock fallback for the last seconds if the digits change color.
        match v.timer {
            Some(Timer::Single) => {
                self.single_since.get_or_insert(now);
            }
            Some(Timer::Double) => self.single_since = None,
            None => {}
        }
        self.late = v.timer != Some(Timer::Double)
            && (now - self.since >= 56_000 || self.single_since.is_some_and(|t| now - t >= 6_000));
        if let Some(p) = v.target {
            let same = self
                .previous
                .filter(|(q, _)| (p.0 - q.0).abs().max((p.1 - q.1).abs()) < 9);
            if same.is_none_or(|(_, t)| now - t >= RETRY_TARGET_MS) {
                if same.is_none() {
                    if let Some((old, _)) = self.previous {
                        self.fading = Some((old, now));
                    }
                    self.targets += 1;
                }
                self.previous = Some((p, now));
                return Ok(Some(Click::Target(p)));
            }
        } else {
            self.previous = None;
        }
        if !self.options.protein && self.late && v.full_stamina() && now >= self.next_station {
            self.next_station = now + REENTER_MS;
            return Ok(Some(Click::Station));
        }
        Ok(None)
    }
}

#[test]
fn protein_preserves_the_gap_between_rounds() {
    let mut s = Session {
        phase: Phase::Playing,
        late: true,
        options: Options {
            protein: true,
            level: 0,
        },
        ..Default::default()
    };
    let mut v = View {
        leave: true,
        stamina: Some(232),
        ..Default::default()
    };
    assert_eq!(s.step(v, 57_000), Ok(None));
    v.leave = false;
    assert_eq!(s.step(v, 57_020), Ok(None));
    assert_eq!(s.step(v, 57_140), Ok(None));
    assert_eq!(s.phase, Phase::Approach);
    assert_eq!(s.rounds, 1);
    assert_eq!(s.tries, 0);
}

// Dry Run uses the very same screenshot already captured for the HUD.
pub fn preview(frame: &crate::eat::vision::Frame, options: Options) -> String {
    let bytes: Vec<u8> = frame.0.iter().flat_map(|p| p.to_le_bytes()).collect();
    let v = Screen::full(&bytes).read(false);
    match v {
        View { menu: Some(0), .. } => "All weights locked".into(),
        View {
            cash: Some(cash), ..
        } if cash.short() => "Need $100 for this station".into(),
        View {
            menu: Some(level), ..
        } => match options.choose(level) {
            Ok(n) => format!(
                "{} level {n} at {:?}",
                if options.level == 0 {
                    "Highest"
                } else {
                    "Selected"
                },
                Click::Level(n).point()
            ),
            Err(reason) => reason.into(),
        },
        View { hand: Some(p), .. } => format!("Green hand at {p:?}"),
        View {
            target: Some(p), ..
        } => format!("Yellow target at {p:?}"),
        View {
            timer: Some(Timer::Single),
            ..
        } => "Final seconds, scanning for targets".into(),
        View {
            timer: Some(Timer::Double),
            ..
        } => "Lifting, scanning for targets".into(),
        View { leave: true, .. } => "Waiting for clear lifting prompt".into(),
        _ => format!("No prompt, station point {GET_UP:?}"),
    }
}

#[derive(Default)]
pub struct Lift {
    dir: std::path::PathBuf,
    options: [Options; 2],
    capture: Capture,
    desktop: desktop::Stream,
    last_visible: Option<u64>,
    session: Session,
    protein: crate::eat::supplement::Batch,
    started: Option<Instant>,
    mode: usize,
    down: Option<Instant>,
    clear_pointer: Option<(Point, Instant)>,
    retry_visible_at: u64,
    next_wide: u64,
    selection: Option<(u8, windows::Pending)>,
    pub eating: bool,
    pub message: &'static str,
}

impl Lift {
    pub fn load(dir: std::path::PathBuf) -> Self {
        let mut lift = Self::default();
        lift.dir = dir;
        lift.options = Options::load(&lift.dir);
        lift
    }
    pub fn options(&self, mode: usize) -> Options {
        self.options[mode - 2]
    }
    pub fn configure(&mut self, mode: usize, level: Option<u8>) {
        let o = &mut self.options[mode - 2];
        if let Some(level) = level {
            if level > 6 {
                return;
            }
            o.level = level;
        } else {
            o.protein = !o.protein;
        }
        if self.mode == mode {
            self.message = "";
        }
        if Options::save(&self.dir, self.options).is_err() {
            self.mode = mode;
            self.message = "Could not save lifting settings";
        }
    }
    pub fn mode(&self) -> Option<usize> {
        self.started.map(|_| self.mode)
    }
    pub fn result(&self, mode: usize) -> Option<String> {
        (self.mode == mode && !self.message.is_empty())
            .then(|| format!("{}  ·  {} rounds", self.message, self.session.rounds))
    }
    pub fn start(&mut self, mode: usize) {
        debug_assert!(matches!(mode, 2 | 3));
        self.mode = mode;
        self.clear_pointer = None;
        self.started = Some(Instant::now());
        self.desktop = desktop::Stream::default();
        self.last_visible = None;
        self.retry_visible_at = 0;
        self.next_wide = 0;
        self.message = "";
        self.selection = None;
        self.eating = false;
        self.protein = Default::default();
        self.session = Session {
            options: self.options(mode),
            ..Default::default()
        };
    }
    pub fn stop(&mut self, message: &'static str) {
        self.release();
        self.protein = Default::default();
        self.selection = None;
        self.started = None;
        self.clear_pointer = None;
        self.desktop = desktop::Stream::default();
        self.message = message;
        self.eating = false;
    }
    pub fn starting(&self) -> bool {
        self.started.is_some_and(|t| t.elapsed().as_millis() < 350)
            && self.session.phase == Phase::Approach
            && self.session.tries == 0
            && self.down.is_none()
            && !self.protein.busy()
            && !self.eating
    }
    pub fn display_state(&self) -> impl PartialEq + use<> {
        let s = &self.session;
        (
            self.mode(),
            s.phase,
            s.level,
            s.tries,
            s.paid,
            s.rounds,
            s.targets,
            s.late,
            s.recovery,
            self.eating,
            self.protein.busy(),
            self.protein.note,
        )
    }
    pub fn label(&self) -> String {
        let s = &self.session;
        if self.protein.busy() {
            return "Checking Protein · Slot 1".into();
        }
        if let Recovery::Waiting(px) = s.recovery {
            return match px {
                Some(p) => format!("Refilling stamina  ·  {}%", u16::from(p) * 100 / 232),
                None => "Waiting for stamina bar".into(),
            };
        }
        let action = match s.phase {
            Phase::Approach => "Finding station",
            Phase::Selecting if s.paid => "Cash changed",
            Phase::Selecting => {
                return format!(
                    "Level {}  ·  Selecting {}/{}",
                    s.level.unwrap_or_default(),
                    s.tries,
                    WEIGHT_ATTEMPTS
                );
            }
            Phase::WaitingHand => "Waiting for hand",
            Phase::Starting => "Starting lift",
            Phase::Playing if s.late => "Finishing",
            Phase::Playing => "Lifting",
        };
        match s.level {
            Some(n) => format!("Level {n}  ·  {action}"),
            None => action.into(),
        }
    }
    pub fn progress(&self) -> String {
        if !self.protein.note.is_empty() && self.session.phase != Phase::Playing {
            return format!("Protein · {}", self.protein.note);
        }
        format!(
            "{} rounds  ·  {} targets",
            self.session.rounds, self.session.targets
        )
    }
    pub fn interval_ms(&self) -> Option<i32> {
        self.started?;
        if self.eating {
            return None;
        }
        if self.session.recovery != Recovery::Ready && self.down.is_none() {
            return Some(60);
        }
        // Polling DXGI skips unchanged frames. GDI and menus retain the normal cadence.
        let fresh = self.session.phase == Phase::Playing
            && self.last_visible.is_some()
            && matches!(self.desktop, desktop::Stream::Active(_));
        Some(if fresh { 4 } else { 8 })
    }

    pub fn release_for_tick(&mut self) -> bool {
        // A slow capture can finish just as the next timer tick becomes due.
        // Never collapse the mouse down and up into the same instant.
        if self.down.is_some_and(|t| t.elapsed().as_millis() < 5) {
            return false;
        }
        self.release();
        true
    }
    fn release(&mut self) {
        if self.down.take().is_some() && !windows::send(windows::mouse_event(MOUSEEVENTF_LEFTUP)) {
            unsafe {
                mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
            }
        }
    }
    fn click(&mut self, game: HWND, click: Click) -> bool {
        if !vision::safe(click.point()) || self.down.is_some() {
            return false;
        }
        let Some(pos) = windows::fast_press(game, click.point()) else {
            return false;
        };
        let at = Instant::now();
        self.down = Some(at);
        self.clear_pointer =
            matches!(click, Click::Target(_) | Click::Hand(_)).then_some(((pos.x, pos.y), at));
        true
    }

    fn clear_glow(&mut self, game: HWND, v: View) {
        // The in-game pointer has a blue halo which can mask an entire
        // neighboring target. Move it aside once the clicked button clears.
        let Some(((x, y), at)) = self.clear_pointer else {
            return;
        };
        if at.elapsed().as_millis() < 90 || v.target.is_some() || v.hand.is_some() {
            return;
        }
        self.clear_pointer = None;
        if self.session.phase != Phase::Playing
            || !v.leave
            || v.timer.is_none()
            || self.session.late
            || self.down.is_some()
            || !windows::ready(game)
        {
            return;
        }
        let mut actual = POINT::default();
        let mut idle = POINT { x: 213, y: 370 };
        unsafe {
            if GetCursorPos(&mut actual) == 0
                || (actual.x, actual.y) != (x, y)
                || ClientToScreen(game, &mut idle) == 0
                || WindowFromPoint(idle) != game
                || GetForegroundWindow() != game
            {
                return;
            }
            if !crate::combat::absolute_move(idle) {
                SetCursorPos(idle.x, idle.y);
            }
        }
    }

    fn scan_area(&self, now: u64, combat_due: bool) -> Area {
        if self.session.phase == Phase::Playing
            && !combat_due
            && now < self.next_wide
            && self.session.missing_since.is_none()
            && self
                .session
                .previous
                .is_none_or(|((x, y), _)| vision::CENTER.contains(x, y))
        {
            vision::CROP
        } else {
            Area::CLIENT
        }
    }

    pub fn tick(
        &mut self,
        game: HWND,
        eat: &mut AutoEat,
        stats: &mut Stats,
        combat: &mut crate::combat::Combat,
    ) {
        let Some(start) = self.started else { return };
        // The longer startup grace only applies when Roblox has yet to
        // regain focus. Once focused, two frames are enough for the panel to hide.
        if start.elapsed().as_millis() < 48 {
            return;
        }
        if !dimensions(game).is_ok_and(|d| d.0 == FALLBACK) {
            self.stop("Restore Roblox to 800 × 599");
            return;
        }
        let protected = self.session.options.protein;
        if self.protein.busy() {
            if combat.tick(game, true, true) {
                self.stop("Combat interrupted training");
                return;
            }
            match self
                .protein
                .tick(game, crate::eat::supplement::Kind::Protein)
            {
                Err(reason) => self.stop(reason),
                Ok(_) => self.session.since = start.elapsed().as_millis() as u64,
            }
            return;
        }
        if self.eating {
            if combat.tick(game, true, true) {
                self.stop("Combat interrupted training");
                return;
            }
            eat.tick_training(game, stats, self.mode, protected);
            if let Some(reason) = eat.stop_reason() {
                self.stop(reason);
            } else if !eat.busy() {
                self.eating = false;
                self.session.since = start.elapsed().as_millis() as u64;
            }
            return;
        }
        // Only take the fast visible path during the timed minigame. Payments
        // and hand detection always use a window capture. If the HUD isn't
        // recognizable, fall back on this tick before making any decision.
        if self.session.phase != Phase::Approach {
            self.desktop.prepare(game);
        }
        let mut visible = self.session.phase == Phase::Playing
            && start.elapsed().as_millis() as u64 >= self.retry_visible_at;
        let (v, now, hunger, low, inventory) = loop {
            let tick = start.elapsed().as_millis() as u64;
            let combat_due = combat.lift_scan_due();
            let area = if visible {
                self.scan_area(tick, combat_due)
            } else {
                Area::CLIENT
            };
            let frame = if !visible {
                self.capture.exact_frame(game)
            } else if let desktop::Stream::Active(dx) = &mut self.desktop {
                match dx.read(game, area) {
                    Some(desktop::Sample::Pixels(pixels)) => Some(pixels),
                    // Release, cancellation and focus checks already ran this tick.
                    // Skip duplicate images but still check combat and stalled displays.
                    Some(desktop::Sample::Unchanged)
                        if !combat_due && self.last_visible.is_some_and(|t| tick - t < 32) =>
                    {
                        return;
                    }
                    other => {
                        if other.is_none() {
                            self.desktop = desktop::Stream::Unavailable;
                        }
                        self.capture.client_region(game, area)
                    }
                }
            } else {
                self.capture.client_region(game, area)
            };
            let now = start.elapsed().as_millis() as u64;
            if let Some(pixels) = frame {
                let screen = Screen::new(pixels, area);
                let v = self.session.read(&screen, now);
                let hunger = screen.hunger();
                if !visible
                    || (v.leave && v.timer.is_some() && hunger.is_some() && v.menu.is_none())
                {
                    self.last_visible = visible.then_some(now);
                    // Only full bitmaps go to consumers expecting 800 x 599.
                    // After a target vanishes widen on the very next sample.
                    let interrupted = if area == Area::CLIENT {
                        self.next_wide = if visible { now + WIDE_INTERVAL_MS } else { 0 };
                        combat.tick_on_lift(game, pixels)
                    } else {
                        if v.target.is_none() && self.session.previous.is_some() {
                            self.next_wide = 0;
                        }
                        combat.tick(game, true, true)
                    };
                    if interrupted {
                        self.stop("Combat interrupted training");
                        return;
                    }
                    let low = eat.config.enabled[self.mode]
                        && hunger.is_some_and(|p| p <= eat.config.low);
                    let inventory = if area == Area::CLIENT
                        && !v.leave
                        && v.hand.is_none()
                        && now >= self.session.due
                        && (self.session.rounds == 0 || v.full_stamina() || low)
                    {
                        crate::eat::vision::Frame::from_bgra(pixels)
                            .hotbar_view()
                            .inventory
                    } else {
                        false
                    };
                    break (v, now, hunger, low, inventory);
                }
            }
            if !visible {
                self.stop("Could not capture Roblox");
                return;
            }
            self.retry_visible_at = now + 1_000;
            visible = false;
        };
        if let Some((level, input)) = &mut self.selection {
            self.session.see_payment(v);
            // Re-read the actual menu during every nudge/settle frame. Dropping
            // Pending also releases an outstanding button on a transition.
            if v.menu.and_then(|n| self.session.options.choose(n).ok()) != Some(*level)
                || self.session.paid
            {
                self.selection = None;
            } else if input.aiming_at_station() && self.session.wait_for_refill(v, now) {
                // Before mouse-down we can pause aiming. Once it is down the
                // pending release must always be polled, even if stamina drops.
                return;
            } else {
                let mut point = POINT {
                    x: 400,
                    y: LEVELS[usize::from(*level - 1)],
                };
                if unsafe { ClientToScreen(game, &mut point) } == 0 || !input.aimed_at(point) {
                    self.stop("Roblox moved. Restart lifting");
                    return;
                }
                match input.poll(game) {
                    Some(true) => {
                        self.selection = None;
                        self.session.due = now + WEIGHT_RECHECK_MS;
                    }
                    Some(false) => self.stop("Weight click blocked. Unlock the mouse"),
                    None => {}
                }
                return;
            }
        }
        // Use only a clear approach. Never run supplement work from a
        // selection nudge, late-game tap or a cropped playing frame.
        if protected
            && !self.protein.done()
            && self.session.phase == Phase::Approach
            && self.session.tries == 0
            && !v.leave
            && v.menu.is_none()
            && v.hand.is_none()
            && v.target.is_none()
            && v.timer.is_none()
            && now >= self.session.due
            && (self.session.rounds == 0 || v.full_stamina())
        {
            if let Err(reason) = self
                .protein
                .tick(game, crate::eat::supplement::Kind::Protein)
            {
                self.stop(reason);
            }
            return;
        }
        let rounds = self.session.rounds;
        let action = self.session.step(v, now);
        if protected && self.session.rounds != rounds {
            self.protein.boundary();
            return;
        }
        let approaching =
            self.session.phase == Phase::Approach && action == Ok(Some(Click::Station));
        // Hunger can prevent a refill. Allow Auto Eat while off the station
        // without spending a station attempt or tapping over the minigame.
        if approaching
            || (low && action == Ok(None) && self.session.can_eat_while_recovering(v, now))
        {
            if hunger.is_none() {
                self.stop("Cannot read game HUD");
                return;
            }
            if inventory {
                self.stop("Close inventory first");
                return;
            }
            eat.tick_training(game, stats, self.mode, protected);
            if let Some(reason) = eat.stop_reason() {
                self.stop(reason);
                return;
            }
            if eat.busy() || low {
                self.eating = eat.busy();
                if approaching {
                    self.session.tries -= 1;
                    self.session.due = now;
                }
                return;
            }
        }
        match action {
            Err(reason) => self.stop(reason),
            Ok(None) => self.clear_glow(game, v),
            Ok(Some(click)) => {
                if matches!(click, Click::Level(_) | Click::Station) {
                    if self.session.phase == Phase::Playing
                        && (low || (!v.leave && hunger.is_none()))
                    {
                        // Save the gap for food, and never tap on blank transition frames.
                        return;
                    }
                    if low && matches!(click, Click::Level(_)) {
                        self.stop("Low food. Leave the station to eat");
                        return;
                    }
                }
                if let Click::Level(level) = click {
                    let spot = click.point();
                    if vision::safe(spot)
                        && let Some(p) = windows::Pending::station(game, spot)
                    {
                        self.selection = Some((level, p));
                    } else {
                        self.stop("Weight click blocked. Check Roblox focus");
                    }
                } else if !self.click(game, click) {
                    self.stop("Click blocked. Check Roblox focus");
                }
            }
        }
    }
}

impl Drop for Lift {
    fn drop(&mut self) {
        self.release();
    }
}
