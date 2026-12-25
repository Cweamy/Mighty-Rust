mod motion;
mod roster;
mod routes;
use crate::{
    HWND,
    eat::{
        vision::Frame,
        windows::{capture, send},
    },
    is_player,
};
use std::{
    fs,
    path::PathBuf,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::POINT,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reading {
    pub red: bool,
    pub hp: u8,
}
pub(crate) fn detect(frame: &Frame) -> Option<Reading> {
    // The red nameplate runs above and below the white player title.
    // The red damage trail INSIDE the health meter is not the combat flag.
    let stripe = |y| {
        (20..152)
            .filter(|&x| {
                let (r, g, b) = frame.rgb(x, y);
                (85..=185).contains(&r) && (g - b).abs() < 9 && (5 * g - 2 * r).abs() < 40
            })
            .count()
    };
    let red = stripe(90) > 94 && stripe(98) > 80;
    let width = health_pixels(|x, y| frame.rgb(x, y))?;
    (width > 3).then_some(Reading {
        red,
        hp: health_percent(width),
    })
}

// Solo reads only the meter itself, including a valid empty bar. No flag,
// combat detector, movement, or disconnect logic is needed for that read.
pub(crate) const HEALTH_AREA: crate::recording::capture::Area = crate::recording::capture::Area {
    x: 18,
    y: 108,
    w: 238,
    h: 5,
};
pub(crate) fn health_percent(width: u8) -> u8 {
    let w = HEALTH_AREA.w as u16;
    ((u16::from(width) * 100 + w / 2) / w) as u8
}
pub(crate) fn health_pixels(rgb: impl Fn(i32, i32) -> (i32, i32, i32)) -> Option<u8> {
    let area = HEALTH_AREA;
    let mut bars = [0u8; 3];
    for (i, y) in [108, 110, 112].into_iter().enumerate() {
        let mut end = area.x;
        let mut invalid = 0;
        for x in area.x..area.x + area.w {
            let (r, g, b) = rgb(x, y);
            if g > 86 && g > b + 34 && r.max(g) > 145 && b < 96 {
                if x - end > 4 {
                    return None;
                }
                end = x + 1;
            } else if !((30..=86).contains(&r) && (r - g).abs() + (g - b).abs() < 10
                || (80..=180).contains(&r) && (g - b).abs() < 8 && (g * 5 - r * 2).abs() < 45)
            {
                invalid += 1;
            }
        }
        if invalid > 10 {
            return None;
        }
        bars[i] = (end - area.x) as u8;
    }
    bars.sort();
    (health_percent(bars[2]) - health_percent(bars[0]) <= 2).then_some(bars[1])
}

// Blue stamina meter between the HP and food bars at 800 x 599.
pub(crate) fn stamina(frame: &Frame) -> Option<u8> {
    stamina_pixels(frame).map(|px| (px as u16 * 100 / 232) as u8)
}

pub(crate) fn stamina_pixels(frame: &Frame) -> Option<u8> {
    stamina_from(|x, y| frame.rgb(x, y))
}

pub(crate) const STAMINA_AREA: crate::recording::capture::Area = crate::recording::capture::Area {
    x: 18,
    y: 121,
    w: 232,
    h: 5,
};

pub(crate) fn stamina_strip(bytes: &[u8]) -> Option<u8> {
    let a = STAMINA_AREA;
    if bytes.len() != a.len() {
        return None;
    }
    stamina_from(|x, y| {
        let i = (((y - a.y) * a.w + x - a.x) * 4) as usize;
        (
            i32::from(bytes[i + 2]),
            i32::from(bytes[i + 1]),
            i32::from(bytes[i]),
        )
    })
}

pub(crate) fn stamina_from(rgb: impl Fn(i32, i32) -> (i32, i32, i32)) -> Option<u8> {
    let area = STAMINA_AREA;
    // Some frames have an obscured row or a ragged right edge. Require
    // three agreeing rows while rejecting isolated blue pixels and blank HUDs.
    let mut rows = [0u8; 5];
    let mut valid = 0;
    'row: for y in area.y..area.y + area.h {
        let mut end = area.x;
        let mut invalid = 0;
        for x in area.x..area.x + area.w {
            let (r, g, b) = rgb(x, y);
            if b >= 145 && b > g + 25 && g > r + 30 {
                if x - end > 4 {
                    continue 'row;
                }
                end = x + 1;
            } else if !((32..=88).contains(&r) && (r - g).abs() + (g - b).abs() <= 10) {
                invalid += 1;
                if invalid > 8 {
                    continue 'row;
                }
            }
        }
        rows[valid] = (end - area.x) as u8;
        valid += 1;
    }
    let rows = &mut rows[..valid];
    rows.sort_unstable();
    let mid = *rows.get(valid / 2)?;
    (rows.iter().filter(|&&v| v.abs_diff(mid) <= 3).count() >= 3).then_some(mid)
}

pub(crate) fn should_walk(walking: bool, percent: Option<u8>) -> bool {
    percent.map_or(walking, |value| value < if walking { 40 } else { 15 })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub escape: bool,
    pub log: LogMode,
    pub run_hp: u8,
    pub log_hp: u8,
    pub power: i32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LogMode {
    #[default]
    Off,
    Stop,
    Close,
}
impl LogMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Stop => "Stop macro",
            Self::Close => "Close Roblox",
        }
    }
    fn saved(self) -> &'static str {
        match self {
            Self::Off => "false",
            Self::Stop => "stop",
            Self::Close => "true",
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            escape: true,
            log: LogMode::Off,
            run_hp: 80,
            log_hp: 10,
            power: 1500,
        }
    }
}
impl Config {
    fn parse(raw: &str) -> Option<Self> {
        let mut parts = raw.split_whitespace();
        let escape = parts.next()?.parse().ok()?;
        // Keep reading the original bool format (true meant close Roblox).
        let log = match parts.next()? {
            "false" => LogMode::Off,
            "true" => LogMode::Close,
            "stop" => LogMode::Stop,
            _ => return None,
        };
        let run_hp = parts.next()?.parse().ok()?;
        let log_hp = parts.next()?.parse().ok()?;
        let power = parts
            .next()
            .unwrap_or("1500")
            .parse::<i32>()
            .ok()?
            .clamp(100, 4000);
        if run_hp > 100 || log_hp == 0 || log_hp >= run_hp {
            return None;
        }
        Some(Self {
            escape,
            log,
            run_hp,
            log_hp,
            power,
        })
    }
    pub fn change(&mut self, log: bool, delta: i8) {
        if log {
            self.log_hp = if delta == 0 {
                10
            } else {
                self.log_hp
                    .saturating_add_signed(delta)
                    .clamp(1, self.run_hp - 1)
            };
            if self.log_hp >= self.run_hp {
                self.run_hp = 80;
            }
        } else {
            self.run_hp = if delta == 0 {
                80
            } else {
                self.run_hp
                    .saturating_add_signed(delta)
                    .clamp(self.log_hp + 1, 100)
            };
            if self.log_hp >= self.run_hp {
                self.log_hp = 10;
            }
        }
    }
}

#[derive(Default, Debug, PartialEq, Clone, Copy)]
pub(crate) enum Response {
    #[default]
    Normal,
    Run,
    Stop,
    Close,
}
#[derive(Default)]
pub(crate) struct Detector {
    hits: u8,
    critical: u8,
    low: u8,
    hp: Option<u8>,
}
impl Detector {
    pub(crate) fn update(&mut self, sample: Option<Reading>, config: Config) -> Response {
        let Some(Reading { red: true, hp }) = sample else {
            *self = Self::default();
            return Response::Normal;
        };
        self.hits = self.hits.saturating_add(1);
        if self.hits >= 2 {
            self.hp = Some(hp);
        }
        self.low = if hp <= config.run_hp {
            self.low.saturating_add(1)
        } else {
            0
        };
        self.critical = if hp <= config.log_hp {
            self.critical.saturating_add(1)
        } else {
            0
        };
        if config.log != LogMode::Off && self.critical >= 3 {
            if config.log == LogMode::Close {
                Response::Close
            } else {
                Response::Stop
            }
        } else if config.escape && self.low >= 2 {
            Response::Run
        } else {
            Response::Normal
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Event {
    Key(u16, bool),
    Flick(i32),
}
#[cfg(test)]
const DIRS: [u16; 4] = [VK_W, VK_A, VK_D, VK_S];

const DASH_RECOVERY_MS: u64 = 220;
const DASH_REFILL_MS: u64 = 3000;
const DASH_LIMIT: u8 = 3;

#[derive(Default)]
struct Dashes {
    used: u8,
    refill_at: u64,
    last: Option<u16>,
    total: usize,
}
impl Dashes {
    fn remaining(&self, now: u64) -> u8 {
        if now >= self.refill_at {
            DASH_LIMIT
        } else {
            DASH_LIMIT - self.used
        }
    }
    fn allowed(&self, now: u64, side: u16) -> bool {
        matches!(side, VK_A | VK_D) && self.last != Some(side) && self.remaining(now) > 0
    }
    // Only a successfully sent Q-down spends a charge. Each one moves
    // the single refill deadline for the whole pool.
    fn sent(&mut self, now: u64, side: u16) {
        debug_assert!(self.allowed(now, side));
        self.used = DASH_LIMIT - self.remaining(now) + 1;
        self.last = Some(side);
        self.refill_at = now + DASH_REFILL_MS;
        self.total += 1;
    }
    fn status(&self, now: u64) -> (u8, u64) {
        (
            self.remaining(now),
            self.refill_at.saturating_sub(now).div_ceil(100),
        )
    }
}

#[derive(Default)]
struct Sprint {
    queue: std::collections::VecDeque<(u64, Event)>,
    next: u64,
    tap_start: Option<u64>,
    full_since: Option<u64>,
    retry_forward: bool,
    recover_until: u64,
    // Side key owned across a dash and the next double tap.
    dash_side: Option<u16>,
    dashes: Dashes,
    seed: u64,
    last_route: usize,
    // History is updated only when a real camera movement is sent.
    last_turns: [i32; 3],
    pairs: usize,
    turns: usize,
    breakouts: usize,
    round: usize,
    walking: bool,
    reverse: bool,
    direction: u16,
    phase: &'static str,
}
impl Sprint {
    fn random(&mut self) -> u64 {
        self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        self.seed >> 32
    }
    fn plan_walk(&mut self) {
        // One sustained step followed immediately by a shorter opposite step.
        // Never start recovery with W: the previous sprint may have just tapped it.
        let (key, duration) = if self.reverse {
            let opposite = match self.direction {
                VK_W => VK_S,
                VK_S => VK_W,
                VK_A => VK_D,
                _ => VK_A,
            };
            (opposite, 450 + self.random() % 251)
        } else {
            let key = if self.direction == 0 {
                VK_A
            } else if matches!(self.direction, VK_A | VK_D) {
                VK_W
            } else if self.random().is_multiple_of(2) {
                VK_A
            } else {
                VK_D
            };
            (key, 1100 + self.random() % 501)
        };
        self.round += 1;
        self.direction = key;
        self.phase = if self.reverse { "Walk reverse" } else { "Walk" };
        self.reverse = !self.reverse;
        self.queue.push_back((duration, Event::Key(key, true)));
        self.queue.push_back((0, Event::Key(key, false)));
    }
    // Avoid repeatedly orbiting a spot or tracing the same left-right path.
    // Keep the planned horizontal direction unless it repeats a short cycle.
    fn steer(&self, proposed: i32) -> i32 {
        let [a, b, c] = self.last_turns;
        let sign = proposed.signum();
        if a != 0 && a == c && b == sign {
            -proposed
        } else {
            proposed
        }
    }
    fn note_flick(&mut self, direction: i32) {
        self.last_turns.rotate_left(1);
        self.last_turns[2] = direction.signum();
        self.turns += 1;
    }

    // Cut away without a third W press or an abrupt stop. The caller has
    // already excluded camera motion. Recheck key ownership before replanning.
    fn break_away(&mut self, now: u64, held: &[u16]) -> bool {
        if self.walking
            || self.tap_start.is_some()
            || now < self.recover_until
            || !held.contains(&VK_W)
            || held.contains(&VK_SPACE)
            || held.contains(&VK_Q)
        {
            return false;
        }
        let side = held.iter().copied().find(|k| matches!(*k, VK_A | VK_D));
        use Event::*;
        let escape = match side {
            Some(VK_A) => VK_D,
            Some(VK_D) => VK_A,
            _ if self.random().is_multiple_of(2) => VK_A,
            _ => VK_D,
        };
        let sign = if escape == VK_A { -1 } else { 1 };
        let hold = 610 + self.random() % 151;
        self.queue.clear();
        self.next = now;
        self.dash_side = None;
        self.retry_forward = false;
        self.full_since = None;
        self.breakouts += 1;
        if let Some(k) = side {
            self.queue.push_back((0, Key(k, false)));
        }
        self.queue.extend([
            (0, Key(escape, true)),
            (hold, Flick(sign)),
            (105, Key(VK_W, false)),
            (0, Key(escape, false)),
        ]);
        true
    }
    fn plan(&mut self, now: u64) {
        use Event::*;
        let retry = std::mem::take(&mut self.retry_forward);
        let n = routes::ROUTES.len();
        // Draw without immediately repeating the previous pattern.
        let index = if self.round == 0 {
            self.random() as usize % n
        } else {
            (self.last_route + 1 + self.random() as usize % (n - 1)) % n
        };
        self.last_route = index;
        let r = &routes::ROUTES[index];
        let carry = self.dash_side.take();
        // Mirror the next route to match the direction already held.
        let mirror = match carry {
            Some(k) if r.side != VK_W => k != r.side,
            None if r.dash.1 > 0 && self.dashes.last.is_some() => self.dashes.last == Some(r.side),
            _ => self.random().is_multiple_of(2),
        };
        let opposite = |k| if k == VK_A { VK_D } else { VK_A };
        let pace = 92 + self.random() % 17;
        let scale = |ms: u64| ms * pace / 100;
        let hold = if retry {
            720
        } else {
            // Let the right drag land while W is still held, even on short routes.
            scale(r.hold).clamp(440, 1500)
        };
        let side = if retry || r.side == VK_W {
            None
        } else if mirror {
            Some(opposite(r.side))
        } else {
            Some(r.side)
        };
        let gap = if carry.is_some() {
            50
        } else {
            50 + self.random() % 9
        };
        let curve = r.turns.map(|x| if mirror { -x } else { x });
        self.round += 1;
        self.direction = carry.or(side).unwrap_or(VK_W);
        self.phase = "Setup";
        let q = &mut self.queue;
        // W needs two uninterrupted edges. Strafe before the pair or after it.
        let mut events = vec![(hold, Key(VK_W, false))];
        let mut end = hold + 110;
        let (offset, duration) = r.dash;
        let dash = (hold as i32 + offset) as u64;
        // A carried strafe must stay held through the W pair. When it matches
        // the previous dash, run this route normally without pressing Q.
        let dash_at = now + 30 + gap + dash;
        let can_dash = duration > 0 && side.is_some_and(|key| self.dashes.allowed(dash_at, key));
        if !retry {
            if can_dash {
                events.extend([(dash, Key(VK_Q, true)), (dash + duration, Key(VK_Q, false))]);
                end = end.max(dash + duration + 85);
            }
            if r.jump > 0 {
                let jump = if can_dash {
                    dash.saturating_sub(48)
                } else {
                    hold / 2
                };
                events.extend([
                    (jump, Key(VK_SPACE, true)),
                    (jump + r.jump, Key(VK_SPACE, false)),
                ]);
            }
        }
        if let Some(mut key) = side {
            let enter = if carry.is_some() {
                0
            } else {
                scale(r.enter).min(hold - 30)
            };
            if carry.is_none() {
                if enter == 0 {
                    q.push_back((0, Key(key, true)));
                } else {
                    events.push((enter, Key(key, true)));
                }
            }
            if r.switch != 0 {
                let earliest = if carry.is_some() { 90 } else { enter + 35 };
                let cut = scale(r.switch).clamp(earliest, end - 40);
                events.push((cut, Key(key, false)));
                key = opposite(key);
                events.push((cut, Key(key, true)));
            }
            if can_dash {
                self.dash_side = Some(key);
            } else {
                events.push((end, Key(key, false)));
            }
        } else if let Some(key) = carry {
            // Even a forward retry must not release the strafe between W taps.
            events.push((90, Key(key, false)));
        }
        q.extend([
            (30, Key(VK_W, true)),
            (gap, Key(VK_W, false)),
            (0, Key(VK_W, true)),
        ]);
        if !retry {
            plan_turns(&mut events, curve, hold);
        }
        events.sort_by_key(|e| e.0);
        let mut previous = 0;
        for (at, event) in events {
            q.back_mut().unwrap().0 = at - previous;
            q.push_back((0, event));
            previous = at;
        }
    }
    fn advance(&mut self, now: u64) -> Option<Event> {
        if now < self.next {
            return None;
        }
        if self.queue.is_empty() {
            if self.walking {
                self.plan_walk();
            } else {
                if now < self.recover_until {
                    return None;
                }
                self.plan(now);
            }
        }
        let (delay, event) = self.queue.pop_front()?;
        self.next = now + delay;
        if self.walking {
            return Some(event);
        }
        match event {
            Event::Key(VK_W, true) => {
                if self.tap_start.take().is_none() {
                    self.tap_start = Some(now);
                    self.phase = "W tap";
                } else {
                    self.phase = "W hold";
                    self.pairs += 1;
                }
            }
            Event::Key(VK_W, false) if self.tap_start.is_none() => {
                self.phase = "Recovery";
                // Measure from W-up, independent of timer jitter on dash events.
                self.recover_until = self.recover_until.max(now + 120);
            }
            Event::Key(VK_W, false) => self.phase = "W gap",
            Event::Key(k @ (VK_A | VK_D), true) => {
                self.direction = k;
                self.phase = if self.phase == "Setup" {
                    "Strafe"
                } else {
                    "Cut"
                };
            }
            Event::Key(VK_SPACE, true) => self.phase = "Jump",
            Event::Key(VK_SPACE, false) => self.phase = "W hold",
            Event::Key(VK_Q, true) => self.phase = "Dash",
            Event::Key(VK_Q, false) => {
                self.phase = "Dash recovery";
                // Wait from the actual Q release, even if the timer ran late.
                self.recover_until = self.recover_until.max(now + DASH_RECOVERY_MS);
            }
            _ => {}
        }
        Some(event)
    }
}
pub(crate) fn movement_input(code: u16, down: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(code as u32, MAPVK_VK_TO_VSC) };
    let extended = if matches!(code, VK_UP | VK_DOWN) {
        KEYEVENTF_EXTENDEDKEY
    } else {
        0
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wScan: scan as u16,
                dwExtraInfo: crate::eat::windows::MACRO_INPUT,
                dwFlags: KEYEVENTF_SCANCODE | extended | if down { 0 } else { KEYEVENTF_KEYUP },
                ..Default::default()
            },
        },
    }
}
pub(crate) fn movement_key(code: u16, down: bool) -> bool {
    send(movement_input(code, down))
}
// mouse_event with ABSOLUTE maps to the primary screen. Aim at pixel centers.
fn normalized(pixel: i32, size: i32) -> Option<i32> {
    if !(0..size).contains(&pixel) {
        return None;
    }
    Some((((pixel as i64 * 2 + 1) * 32768) / size as i64) as i32)
}

pub(crate) fn absolute_move(pt: POINT) -> bool {
    unsafe {
        let (Some(x), Some(y)) = (
            normalized(pt.x, GetSystemMetrics(SM_CXSCREEN)),
            normalized(pt.y, GetSystemMetrics(SM_CYSCREEN)),
        ) else {
            return false;
        };
        mouse_event(MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_MOVE, x, y, 0, 0);
        true
    }
}

fn pressed(key: u16) -> bool {
    unsafe { GetAsyncKeyState(key as i32) < 0 }
}

// A short, bounded right-drag. Never recenter while the button is held:
// remote sessions may otherwise interpret the warp as an opposite turn.
#[derive(Clone, Copy, PartialEq, Debug)]
enum DragPhase {
    Nudge,
    Return,
    Refresh,
    Settle,
    Held,
    Dragging,
    Flicked,
    Released,
}
impl DragPhase {
    fn owns_button(self) -> bool {
        matches!(self, Self::Held | Self::Dragging | Self::Flicked)
    }
    fn aim(self) -> Option<(i32, Self, u64)> {
        match self {
            Self::Nudge => Some((3, Self::Return, 40)),
            Self::Return => Some((-3, Self::Refresh, 40)),
            Self::Refresh => Some((0, Self::Settle, 80)),
            _ => None,
        }
    }
    fn movement(self, remaining: i32) -> Option<(i32, Self, u64)> {
        match self {
            // Establish the drag before the main flick. Roblox can use the
            // first movement just to switch from a click to camera rotation.
            Self::Held => Some((remaining.clamp(-12, 12), Self::Dragging, 40)),
            Self::Dragging => Some((remaining, Self::Flicked, 55)),
            _ => None,
        }
    }
}
fn turn_input(flags: u32, dx: i32) -> bool {
    send(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dwFlags: flags,
                ..Default::default()
            },
        },
    })
}
const CURSOR_SETTLE_MS: u64 = 40;
const RELEASE_MS: u64 = 110;
struct Turn {
    game: HWND,
    origin: POINT,
    anchor: POINT,
    recentered: bool,
    remaining: i32,
    phase: DragPhase,
    next: u64,
    expires: u64,
}

// Use the strongest sweep so small corrections don't cancel a flick.
fn flick_delta(curve: [i32; 5], power: i32) -> Option<i32> {
    curve
        .into_iter()
        .max_by_key(|x| x.abs())
        .filter(|x| x.abs() >= 35)
        .map(|x| x.signum() * power)
}

// Time the flick from the curve peak, reserving time to prime the drag.
// On long runs preserve a strong change of direction as a separate flick.
fn plan_turns(events: &mut Vec<(u64, Event)>, curve: [i32; 5], hold: u64) {
    let Some(sign) = flick_delta(curve, 1) else {
        return;
    };
    let peak = curve
        .iter()
        .enumerate()
        .max_by_key(|(_, v)| v.abs())
        .unwrap()
        .0;
    let room = hold.saturating_sub(440);
    if room >= 800
        && let Some(first) = curve[..2].iter().find(|v| v.abs() >= 750)
        && curve[3..]
            .iter()
            .any(|v| v.abs() >= 750 && v.signum() != first.signum())
    {
        events.push((0, Event::Flick(first.signum())));
        events.push((room.min(hold * 3 / 5), Event::Flick(-first.signum())));
    } else {
        events.push((room * peak as u64 / 4, Event::Flick(sign)));
    }
}

impl Turn {
    fn start(game: HWND, dx: i32, now: u64) -> Option<Self> {
        unsafe {
            if pressed(VK_RBUTTON) || GetForegroundWindow() != game {
                return None;
            }
            let mut origin = POINT::default();
            if crate::ClientToScreen(game, &mut origin) == 0 {
                return None;
            }
            // Use the same height as Roblox's cursor lock. A move from a
            // roster row must be processed before the camera takes the mouse.
            let anchor = POINT {
                x: origin.x + 400,
                y: origin.y + 299,
            };
            if WindowFromPoint(anchor) != game {
                return None;
            }
            // Match Striking Speed's buy positioning even when already centered.
            if !absolute_move(anchor) && SetCursorPos(anchor.x, anchor.y) == 0 {
                return None;
            }
            Some(Self {
                game,
                origin,
                anchor,
                remaining: dx,
                recentered: false,
                phase: DragPhase::Nudge,
                next: now + CURSOR_SETTLE_MS,
                expires: now + 1000,
            })
        }
    }
    fn advance(&mut self, now: u64) -> bool {
        if now >= self.expires {
            return false;
        }
        if now < self.next {
            return true;
        }
        if pressed(VK_RBUTTON) != self.phase.owns_button() {
            return false;
        }
        unsafe {
            let mut pt = POINT::default();
            let mut origin = POINT::default();
            if GetForegroundWindow() != self.game
                || GetCursorPos(&mut pt) == 0
                || crate::ClientToScreen(self.game, &mut origin) == 0
                || origin.x != self.origin.x
                || origin.y != self.origin.y
            {
                return false;
            }
            match self.phase {
                DragPhase::Released => {
                    // An unlocked remote cursor may have travelled beyond the client.
                    // Only restore it once the camera has finished releasing RMB.
                    if WindowFromPoint(pt) != self.game && WindowFromPoint(self.anchor) == self.game
                    {
                        absolute_move(self.anchor);
                    }
                    return false;
                }
                DragPhase::Flicked => {
                    if !turn_input(MOUSEEVENTF_RIGHTUP, 0) {
                        return false;
                    }
                    self.phase = DragPhase::Released;
                    self.next = now + RELEASE_MS;
                }
                DragPhase::Nudge | DragPhase::Return | DragPhase::Refresh | DragPhase::Settle => {
                    if WindowFromPoint(self.anchor) != self.game {
                        return false;
                    }
                    // Never correct the pointer with the right button down.
                    if self.phase != DragPhase::Return
                        && (pt.x != self.anchor.x || pt.y != self.anchor.y)
                    {
                        if self.recentered || SetCursorPos(self.anchor.x, self.anchor.y) == 0 {
                            return false;
                        }
                        self.recentered = true;
                        if self.phase == DragPhase::Settle {
                            self.phase = DragPhase::Refresh;
                        }
                        self.next = now + CURSOR_SETTLE_MS;
                        return true;
                    }
                    if WindowFromPoint(pt) != self.game {
                        return false;
                    }
                    if let Some((dx, phase, wait)) = self.phase.aim() {
                        mouse_event(MOUSEEVENTF_MOVE, dx, 0, 0, 0);
                        self.phase = phase;
                        self.next = now + wait;
                    } else {
                        if !turn_input(MOUSEEVENTF_RIGHTDOWN, 0) {
                            return false;
                        }
                        self.phase = DragPhase::Held;
                        self.next = now + 60;
                    }
                }
                _ if WindowFromPoint(pt) != self.game
                    || (pt.x - self.anchor.x).abs()
                        > if self.phase == DragPhase::Dragging {
                            64
                        } else {
                            5
                        }
                    || (pt.y - self.anchor.y).abs() > 3 =>
                {
                    return false;
                }
                DragPhase::Held | DragPhase::Dragging => {
                    let Some((dx, phase, delay)) = self.phase.movement(self.remaining) else {
                        return false;
                    };
                    mouse_event(MOUSEEVENTF_MOVE, dx, 0, 0, 0);
                    self.remaining -= dx;
                    self.phase = phase;
                    self.next = now + delay;
                }
            }
            true
        }
    }
}
impl Drop for Turn {
    fn drop(&mut self) {
        unsafe {
            if self.phase.owns_button() {
                mouse_event(MOUSEEVENTF_RIGHTUP, 0, 0, 0, 0);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Test {
    Movement,
    Turn,
    List,
    RunList,
}
impl Test {
    pub fn scans(self) -> bool {
        matches!(self, Self::List | Self::RunList)
    }
}
pub struct Combat {
    pub cfg: Config,
    pub roster: roster::Scan,
    path: PathBuf,
    started: Instant,
    scan: u64,
    detector: Detector,
    response: Response,
    sprint: Sprint,
    held: Vec<u16>,
    test_until: Option<u64>,
    pub test: Test,
    pub result: String,
    turn: Option<Turn>,
    deferred: Option<(u64, i32)>,
    motion: motion::Watch,
    sent_close: bool,
    pending_log: Option<LogMode>,
    pub failed: bool,
}
impl Combat {
    pub fn load(dir: PathBuf) -> Self {
        let path = dir.join("combat.txt");
        let mut roster = roster::Scan::default();
        let prefs = fs::read_to_string(dir.join("evasion.txt")).unwrap_or_default();
        // Only the second legacy flag controls the player list. Ignore the retired first flag.
        roster.enabled = prefs.split_whitespace().nth(1) == Some("true");
        let cfg = fs::read_to_string(&path)
            .ok()
            .and_then(|s| Config::parse(&s))
            .unwrap_or_default();
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        Self {
            cfg,
            roster,
            path,
            started: Instant::now(),
            scan: 0,
            detector: Detector::default(),
            response: Response::Normal,
            held: Vec::new(),
            test_until: None,
            test: Test::Movement,
            result: String::new(),
            sprint: Sprint {
                seed,
                ..Default::default()
            },
            turn: None,
            deferred: None,
            motion: Default::default(),
            sent_close: false,
            pending_log: None,
            failed: false,
        }
    }
    pub fn save(&mut self) {
        let c = self.cfg;
        let extra = fs::write(
            self.path.with_file_name("evasion.txt"),
            format!("false {}", self.roster.enabled),
        );
        self.failed = fs::write(
            &self.path,
            format!(
                "{} {} {} {} {}",
                c.escape,
                c.log.saved(),
                c.run_hp,
                c.log_hp,
                c.power
            ),
        )
        .is_err()
            || extra.is_err();
    }
    pub fn take_log(&mut self) -> Option<LogMode> {
        self.pending_log.take()
    }
    pub fn attacked(&self) -> bool {
        self.detector.hp.is_some() && !self.testing()
    }
    pub fn alert(&self) -> Option<String> {
        self.detector.hp.map(|hp| format!("Attacked   {hp}% HP"))
    }
    pub fn dash_status(&self) -> (u8, u64) {
        self.sprint
            .dashes
            .status(self.started.elapsed().as_millis() as u64)
    }
    pub fn dash_label(&self) -> String {
        let (left, tenths) = self.dash_status();
        let total = self.sprint.dashes.total;
        if tenths == 0 {
            format!("Dash {left}/3  ·  {total} used")
        } else {
            format!(
                "Dash {left}/3  ·  {}.{}s  ·  {total} used",
                tenths / 10,
                tenths % 10
            )
        }
    }
    pub fn movement(&self) -> Option<(usize, &'static str, &'static str)> {
        let s = &self.sprint;
        let direction = match s.direction {
            VK_W => "Forward",
            VK_A => "Left",
            VK_D => "Right",
            VK_S => "Back",
            _ => return None,
        };
        (s.round > 0).then_some((s.round, direction, s.phase))
    }
    // The movement label temporarily has no direction at the transition
    // out of recovery. Keep combat active through this gap, independent of UI.
    pub fn evading(&self) -> bool {
        !self.testing() && self.response == Response::Run
    }
    fn stop(&mut self) {
        if self.response == Response::Run {
            self.response = Response::Normal;
        }
        self.roster.stop();
        self.release_inputs();
        self.sprint.round = 0;
        self.sprint.last_turns = [0; 3];
        self.sprint.pairs = 0;
        // Restarting a test must not replenish unspent cooldown time.
        self.sprint.dashes.total = 0;
        self.sprint.turns = 0;
        self.sprint.breakouts = 0;
        self.sprint.full_since = None;
        self.sprint.retry_forward = false;
        self.motion = Default::default();
    }
    fn release_inputs(&mut self) {
        if self.turn.is_some() {
            self.roster
                .released(self.started.elapsed().as_millis() as u64);
        }
        self.turn = None;
        self.deferred = None;
        for code in self.held.drain(..).rev() {
            movement_key(code, false);
        }
        self.motion.reset();
        self.sprint.queue.clear();
        self.sprint.dash_side = None;
        self.sprint.next = 0;
        self.sprint.tap_start = None;
    }
    pub fn testing(&self) -> bool {
        self.test_until.is_some()
    }
    pub fn start_test(&mut self, test: Test) {
        self.test = test;
        if test.scans() {
            self.roster.status = "Looking for Players".into();
        }
        self.stop();
        self.result.clear();
        self.scan = 0;
        self.test_until =
            Some(self.started.elapsed().as_millis() as u64 + self.duration() * 1000 + 500);
    }
    pub fn end_test(&mut self, why: impl Into<String>) {
        self.test_until = None;
        self.result = why.into();
        if self.result == "Test complete" && self.test == Test::Movement {
            self.result = format!(
                "{} W pairs · {} dashes · {} flicks · {} wall cuts",
                self.sprint.pairs,
                self.sprint.dashes.total,
                self.sprint.turns,
                self.sprint.breakouts
            );
        } else if let Some((n, dir, phase)) = self.movement() {
            self.result
                .push_str(&format!("   /   #{n} {dir} - {phase}"));
        }
        self.stop();
    }
    fn duration(&self) -> u64 {
        if self.test.scans() { 45 } else { 10 }
    }
    pub fn seconds(&self) -> u64 {
        self.test_until
            .unwrap_or(0)
            .saturating_sub(self.started.elapsed().as_millis() as u64)
            .div_ceil(1000)
            .min(self.duration())
    }
    fn update_stamina(&mut self, percent: Option<u8>, now: u64) {
        let walking = should_walk(self.sprint.walking, percent);
        if !walking
            && !self.sprint.walking
            && self.sprint.round > 0
            && percent.is_some_and(|v| v >= 99)
        {
            let start = *self.sprint.full_since.get_or_insert(now);
            if now.saturating_sub(start) >= 1750 && self.sprint.tap_start.is_none() {
                // Finish this hold and use the normal recovery window.
                // High regen can leave the meter full even during a sprint.
                self.sprint.full_since = None;
                self.sprint.retry_forward = true;
                return;
            }
        } else {
            self.sprint.full_since = None;
        }
        if walking == self.sprint.walking {
            return;
        }
        self.release_inputs();
        let s = &mut self.sprint;
        s.walking = walking;
        s.retry_forward = !walking;
        s.reverse = false;
        s.direction = 0;
        s.recover_until = now + 120;
    }
    fn observe(&mut self, frame: Option<&Frame>, now: u64) {
        let percent = frame.and_then(stamina);
        self.update_stamina(percent, now);
        let Some(f) =
            frame.filter(|_| percent.is_some() && !self.sprint.walking && self.sprint.round > 0)
        else {
            self.motion.reset();
            return;
        };
        // A short W-up between sprints is not a new scene. Keep our samples
        // across it but never issue a cut during a tap, jump, dash or recovery.
        if self.turn.is_some() || self.held.contains(&VK_SPACE) || self.held.contains(&VK_Q) {
            self.motion.reset();
            return;
        }
        if self.motion.blocked(f, now) && self.sprint.break_away(now, &self.held) {
            self.deferred = None;
        }
    }
    fn scan_roster(&mut self, game: HWND, f: &Frame, now: u64) {
        let waiting = self
            .deferred
            .is_some_and(|(at, _)| now.saturating_sub(at) <= 850);
        self.roster.step(game, f, now, self.turn.is_some(), waiting);
    }
    fn scan_due(&self, now: u64) -> bool {
        now >= self.scan && self.sprint.tap_start.is_none()
    }
    fn drive(&mut self, game: HWND, now: u64) -> bool {
        let mut finished = false;
        if self.sprint.tap_start.is_none()
            && let Some(turn) = self.turn.as_mut()
        {
            let before = turn.remaining;
            finished = !turn.advance(now);
            if before != 0 && turn.remaining == 0 {
                self.sprint.note_flick(before);
                self.motion.turned(now);
            }
        }
        if finished {
            self.turn = None;
            self.roster.released(now);
        }
        // A capture or a delayed UI tick may miss the second W window.
        // Release setup keys and retry after a full cooldown in that case.
        let now = self.started.elapsed().as_millis() as u64;
        if self.sprint.tap_start.is_some_and(|start| now - start > 110) {
            self.release_inputs();
            self.sprint.phase = "Late tap";
            self.sprint.recover_until = now + 120;
            return true;
        }
        if self.sprint.tap_start.is_none()
            && self.turn.is_none()
            && self.roster.free(now)
            && !self.sprint.walking
            && let Some((at, dx)) = self.deferred.take()
            && now.saturating_sub(at) <= 850
        {
            self.turn = Turn::start(game, self.sprint.steer(dx), now);
        }
        // Finish the short W tap and gap in one pass. Rendering and game
        // capture can otherwise add a whole Windows timer tick to each edge.
        let mut now = now;
        while let Some(event) = self.sprint.advance(now) {
            match event {
                Event::Key(code, down) => {
                    if down && pressed(code)
                        || unsafe { GetForegroundWindow() != game }
                        || !movement_key(code, down)
                    {
                        if !self.testing() {
                            self.stop();
                        }
                        return false;
                    }
                    if down {
                        if code == VK_Q {
                            self.sprint.dashes.sent(
                                self.started.elapsed().as_millis() as u64,
                                self.sprint.direction,
                            );
                        }
                        self.held.push(code);
                    } else {
                        self.held.retain(|&k| k != code);
                    }
                    if code == VK_W
                        && let Some(start) = self.sprint.tap_start
                    {
                        let delay = self.sprint.next.saturating_sub(now);
                        std::thread::sleep(std::time::Duration::from_millis(delay));
                        now = self.started.elapsed().as_millis() as u64;
                        if pressed(VK_ESCAPE) || unsafe { GetForegroundWindow() != game } {
                            self.release_inputs();
                            return false;
                        }
                        if now - start > 110 {
                            self.release_inputs();
                            self.sprint.recover_until = now + 150;
                            return true;
                        }
                        if !down && self.testing() {
                            eprintln!(
                                "Sprint #{} · W gap {delay} · double tap {} ms",
                                self.sprint.round,
                                now - start
                            );
                        }
                    }
                }
                Event::Flick(sign) => {
                    let dx = sign * self.cfg.power;
                    if self.turn.is_none() && self.roster.free(now) {
                        self.deferred = None;
                        self.turn = Turn::start(game, self.sprint.steer(dx), now);
                    } else {
                        self.deferred = Some((now, dx));
                    }
                }
            }
        }
        true
    }
    pub fn suspend(&mut self) {
        self.test_until = None;
        self.stop();
        self.detector = Detector::default();
        self.response = Response::Normal;
        self.scan = 0;
        self.sent_close = false;
        self.pending_log = None;
    }
    pub fn tick(&mut self, game: HWND, active: bool, collapsed: bool) -> bool {
        self.tick_with_capture(game, active, collapsed, || capture(game))
    }
    pub fn lift_scan_due(&self) -> bool {
        self.testing()
            || self.response != Response::Normal
            || self.scan_due(self.started.elapsed().as_millis() as u64)
    }
    pub fn tick_on_lift(&mut self, game: HWND, pixels: &[u8]) -> bool {
        // Only materialize the HUD frame when combat is due for a sample.
        self.tick_with_capture(game, true, true, || Some(Frame::from_bgra(pixels)))
    }
    fn tick_with_capture(
        &mut self,
        game: HWND,
        active: bool,
        collapsed: bool,
        sample: impl FnOnce() -> Option<Frame>,
    ) -> bool {
        let now = self.started.elapsed().as_millis() as u64;
        self.roster.poll();
        if let Some(until) = self.test_until {
            if now >= until {
                match self.test {
                    Test::List | Test::RunList => self.end_test("List timeout"),
                    _ => self.end_test("Test complete"),
                }
            } else if now + self.duration() * 1000 < until {
                return true;
            } else if !collapsed {
                self.end_test("Stopped - panel open");
            } else if unsafe { GetForegroundWindow() != game } || !is_player(game) {
                self.end_test("Stopped - Roblox lost focus");
            } else if [VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_LBUTTON, VK_ESCAPE]
                .into_iter()
                .any(pressed)
            {
                self.end_test("Stopped by input");
            } else if self.test.scans() {
                if self.roster.complete() {
                    self.end_test("List test finished");
                } else if self.scan_due(now) {
                    self.scan = now + 150;
                    if let Some(f) = capture(game) {
                        if f.hotbar_view().inventory {
                            self.end_test("Close inventory first");
                        } else {
                            if self.test == Test::RunList {
                                self.observe(Some(&f), now);
                            }
                            self.scan_roster(game, &f, now);
                        }
                    } else {
                        self.end_test("Restore Roblox to 800 × 599");
                    }
                }
                if self.testing()
                    && self.test == Test::RunList
                    && !self.roster.done()
                    && !self.drive(game, now)
                {
                    self.end_test("Input blocked");
                }
                if self.test == Test::RunList && self.roster.done() {
                    self.release_inputs();
                }
            } else if self.test == Test::Turn {
                if let Some(turn) = &mut self.turn {
                    if !turn.advance(now) {
                        let power = self.cfg.power;
                        let sent = power - turn.remaining;
                        let result = match turn.phase {
                            DragPhase::Nudge | DragPhase::Return | DragPhase::Refresh => {
                                "Center refresh interrupted".to_string()
                            }
                            DragPhase::Settle => "RMB blocked before press".to_string(),
                            DragPhase::Held => "RMB interrupted before drag".to_string(),
                            DragPhase::Dragging => "Drag interrupted before flick".to_string(),
                            DragPhase::Flicked => "Flick sent · RMB interrupted".to_string(),
                            DragPhase::Released => format!("RMB drag sent · {sent} / {power} px"),
                        };
                        self.end_test(result);
                    }
                } else {
                    self.turn = Turn::start(game, self.cfg.power, now);
                    if self.turn.is_none() {
                        self.end_test("Turn blocked - check focus and cursor");
                    }
                }
            } else {
                if self.scan_due(now) {
                    self.scan = now + 150;
                    let frame = capture(game);
                    self.observe(frame.as_ref(), now);
                }
                if !self.drive(game, now) {
                    self.end_test("Input blocked");
                }
            }
            return true;
        }
        if !active || unsafe { IsIconic(game) != 0 } || (self.scan_due(now) && !is_player(game)) {
            self.suspend();
            return false;
        }
        let mut sampled = None;
        if self.scan_due(now) {
            self.scan = now + 150;
            let frame = sample();
            self.observe(frame.as_ref(), now);
            let reading = frame.as_ref().and_then(detect);
            self.response = self.detector.update(reading, self.cfg);
            sampled = frame;
            if self.detector.hp.is_none() {
                self.sent_close = false;
            }
        }
        if !collapsed
            || unsafe { GetForegroundWindow() != game }
            || [VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_LBUTTON]
                .into_iter()
                .any(pressed)
        {
            self.stop();
            return false;
        }
        match self.response {
            Response::Normal => {
                self.stop();
                false
            }
            Response::Stop | Response::Close => {
                self.stop();
                if !self.sent_close && is_player(game) {
                    self.sent_close = true;
                    // The overlay releases the training inputs and can save a
                    // replay before it requests a close on this very tick.
                    self.pending_log = Some(self.cfg.log);
                }
                true
            }
            Response::Run => {
                if self.roster.enabled
                    && let Some(frame) = sampled
                {
                    self.scan_roster(game, &frame, now);
                }
                self.drive(game, now);
                true
            }
        }
    }
}
impl Drop for Combat {
    fn drop(&mut self) {
        self.stop();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::eat::vision::{HEIGHT, WIDTH};
    fn sample(hp: u8) -> Option<Reading> {
        Some(Reading { red: true, hp })
    }
    #[test]
    fn compact_stamina_has_the_same_thresholds_as_full_frames() {
        let mut full = Frame(vec![0; WIDTH * HEIGHT]);
        let a = STAMINA_AREA;
        let mut strip = vec![0; a.len()];
        assert!(stamina_strip(&strip).is_none());
        assert!(stamina_strip(&strip[4..]).is_none());
        for end in 0..=232 {
            for y in 0..5 {
                for x in 0..232 {
                    let pixel: u32 = if y == 1 {
                        0
                    } else if x < end {
                        0x53b8ea
                    } else {
                        0x434343
                    };
                    full.0[(121 + y) * WIDTH + 18 + x] = pixel;
                    let offset = 4 * (232 * y + x);
                    strip[offset..offset + 4].copy_from_slice(&pixel.to_le_bytes());
                }
            }
            assert_eq!(stamina_strip(&strip), Some(end as u8));
            assert_eq!(stamina_strip(&strip), stamina_pixels(&full));
        }
    }
    #[test]
    fn stamina_needs_three_matching_rows() {
        let mut f = Frame(vec![0; WIDTH * HEIGHT]);
        for y in [121, 122, 124, 125] {
            let start = y * WIDTH + 18;
            f.0[start..start + 232].fill(0x434343);
            f.0[start..start + if y == 125 { 90 } else { 160 }].fill(0x53b8ea);
        }
        assert_eq!(stamina_pixels(&f), Some(160));
        f.0[121 * WIDTH..122 * WIDTH].fill(0);
        assert_eq!(stamina_pixels(&f), None);
    }
    #[test]
    fn stamina_bar_and_recovery() {
        let mut f = Frame(vec![0; WIDTH * HEIGHT]);
        assert_eq!(stamina(&f), None);
        for pct in [0usize, 14, 15, 39, 40, 86, 100] {
            for y in [121, 123, 125] {
                let start = y * WIDTH + 18;
                f.0[start..start + 232].fill(0x434343);
                f.0[start..start + (pct * 232).div_ceil(100)].fill(0x53b8ea);
            }
            assert_eq!(stamina(&f), Some(pct as u8));
        }
        let mut c = Combat::load(std::env::temp_dir().join("mighty-rust-stamina-test"));
        c.sprint.plan(0);
        c.update_stamina(Some(15), 0);
        assert!(!c.sprint.walking);
        c.update_stamina(Some(14), 1);
        assert!(c.sprint.queue.is_empty());
        c.update_stamina(None, 2);
        c.update_stamina(Some(39), 3);
        assert!(c.sprint.walking);
        let mut now = 4;
        for i in 0..12 {
            let Some(Event::Key(key, true)) = c.sprint.advance(now) else {
                panic!()
            };
            assert!(DIRS.contains(&key));
            if i % 4 == 2 {
                assert_eq!(key, VK_W);
            }
            if i % 4 == 3 {
                assert_eq!(key, VK_S);
            }
            if i % 2 == 0 {
                assert!(c.sprint.next - now >= 1100);
            }
            now = c.sprint.next;
            assert_eq!(c.sprint.advance(now), Some(Event::Key(key, false)));
        }
        c.update_stamina(Some(40), now);
        assert!(!c.sprint.walking);
        assert_eq!(c.sprint.advance(now + 119), None);
        assert_eq!(c.sprint.advance(now + 120), Some(Event::Key(VK_W, true)));
    }
    #[test]
    fn combat_thresholds_and_close_opt_in() {
        let mut d = Detector::default();
        let mut cfg = Config::default();
        for _ in 0..3 {
            assert_eq!(d.update(sample(92), cfg), Response::Normal);
        }
        assert_eq!(d.hp, Some(92));
        assert_eq!(d.update(sample(80), cfg), Response::Normal);
        assert_eq!(d.update(sample(80), cfg), Response::Run);
        for _ in 0..4 {
            assert_eq!(d.update(sample(7), cfg), Response::Run);
        }
        assert_eq!(d.update(None, cfg), Response::Normal);
        assert_eq!(d.hp, None);
        cfg.log = LogMode::Close;
        assert_eq!(d.update(sample(10), cfg), Response::Normal);
        assert_eq!(d.update(sample(10), cfg), Response::Run);
        assert_eq!(d.update(sample(10), cfg), Response::Close);
        assert_eq!(
            d.update(Some(Reading { red: false, hp: 8 }), cfg),
            Response::Normal
        );
        assert!(Config::parse("true true 80 80").is_none());
    }
    #[test]
    fn wall_cut_maintains_w_and_releases_both_keys() {
        for (current, other, sign) in [(VK_A, VK_D, 1), (VK_D, VK_A, -1)] {
            let mut s = Sprint {
                dash_side: Some(current),
                retry_forward: true,
                ..Default::default()
            };
            s.queue.push_back((0, Event::Key(VK_Q, true)));
            assert!(s.break_away(500, &[VK_W, current]));
            assert_eq!(s.advance(500), Some(Event::Key(current, false)));
            assert_eq!(s.advance(500), Some(Event::Key(other, true)));
            assert_eq!(s.advance(500), Some(Event::Flick(sign)));
            let end = s.next;
            assert!((1110..=1260).contains(&end));
            assert_eq!(s.advance(end), Some(Event::Key(VK_W, false)));
            assert_eq!(s.advance(end + 105), Some(Event::Key(other, false)));
            assert!(s.queue.is_empty() && s.dash_side.is_none() && !s.retry_forward);
            assert!(s.advance(end + 119).is_none());
        }
    }
    #[test]
    fn wall_cut_never_interrupts_dash_jump_walk_tap_or_recovery() {
        let mut s = Sprint::default();
        s.queue.push_back((0, Event::Key(VK_W, false)));
        for keys in [&[VK_W, VK_Q][..], &[VK_SPACE, VK_W], &[VK_A], &[]] {
            assert!(!s.break_away(100, keys));
        }
        s.walking = true;
        assert!(!s.break_away(100, &[VK_W]));
        s.walking = false;
        s.tap_start = Some(80);
        assert!(!s.break_away(100, &[VK_W]));
        s.tap_start = None;
        s.recover_until = 120;
        assert!(!s.break_away(100, &[VK_W]));
        assert_eq!(s.queue.len(), 1);
        assert_eq!(s.breakouts, 0);
    }
    #[test]
    fn recovery_gap_keeps_evasion_active_until_stopped() {
        let mut c = Combat::load(std::env::temp_dir().join("mighty-rust-evade-gap"));
        c.response = Response::Run;
        c.sprint.round = 2;
        c.update_stamina(Some(12), 0);
        assert!(c.evading());
        c.update_stamina(Some(41), 800);
        assert!(c.movement().is_none());
        assert!(c.evading());
        assert!(c.sprint.advance(919).is_none());
        assert_eq!(c.sprint.advance(920), Some(Event::Key(VK_W, true)));
        c.stop();
        assert!(!c.evading());
    }
    #[test]
    fn flicks_break_repeated_orbits_and_backtracking() {
        let mut s = Sprint::default();
        for d in [1, 1, 1] {
            s.note_flick(d);
        }
        assert_eq!(s.steer(1500), -1500);
        for d in [-1, 1, -1] {
            s.note_flick(d);
        }
        assert_eq!(s.steer(1500), -1500);
        assert_eq!(s.steer(-1500), -1500);
        let mut events = vec![];
        plan_turns(&mut events, [-1000, 25, 0, 30, 900], 1500);
        assert_eq!(events, [(0, Event::Flick(-1)), (900, Event::Flick(1))]);
        events.clear();
        plan_turns(&mut events, [-1000, 25, 0, 30, 900], 440);
        assert_eq!(events, [(0, Event::Flick(-1))]);
        events.clear();
        plan_turns(&mut events, [10, 25, 0, 30, -900], 820);
        assert_eq!(events, [(380, Event::Flick(-1))]);
    }
    #[test]
    fn synthetic_patterns_keep_key_pairs_balanced() {
        let mut s = Sprint::default();
        let mut seen = std::collections::HashSet::new();
        let (mut side, mut dash, mut short) = (0, 0, 0);
        let mut held = Vec::new();
        for i in 0..10000 {
            let last = s.last_route;
            s.plan(0);
            if i > 0 {
                assert_ne!(last, s.last_route);
            }
            seen.insert(s.last_route);
            let mut w = Vec::new();
            let mut time = 0;
            let mut turns = 0;
            for (delay, event) in s.queue.drain(..) {
                match event {
                    Event::Key(k, down) => {
                        assert!(!matches!(k, VK_S | VK_UP | VK_DOWN));
                        if k == VK_W {
                            if w.len() == 2 && held.iter().any(|k| matches!(*k, VK_A | VK_D)) {
                                side += 1;
                            }
                            w.push(time);
                        }
                        if down {
                            assert!(!held.contains(&k));
                            if k == VK_Q {
                                dash += 1;
                            }
                            held.push(k);
                            assert!(!(held.contains(&VK_A) && held.contains(&VK_D)));
                        } else {
                            assert!(held.contains(&k));
                            held.retain(|&x| x != k);
                        }
                    }
                    Event::Flick(_) => {
                        turns += 1;
                        assert!(held.contains(&VK_W));
                    }
                }
                time += delay;
            }
            assert_eq!(held.as_slice(), s.dash_side.as_slice());
            assert!((1..=2).contains(&turns));
            assert_eq!(w.len(), 4);
            assert_eq!(w[1] - w[0], 30);
            assert!((50..=58).contains(&(w[2] - w[1])));
            let duration = w[3] - w[2];
            assert!((440..=1500).contains(&duration));
            if duration < 650 {
                short += 1;
            }
        }
        assert_eq!(seen.len(), routes::ROUTES.len());
        assert!((8000..9600).contains(&side));
        assert!((4000..6000).contains(&dash));
        assert!((6000..8500).contains(&short));
    }
    #[test]
    fn turn_refreshes_center_before_right_down() {
        let mut phase = DragPhase::Nudge;
        for (expected, delay) in [(3, 40), (-3, 40), (0, 80)] {
            assert!(!phase.owns_button());
            let (dx, next, wait) = phase.aim().unwrap();
            assert_eq!((dx, wait), (expected, delay));
            phase = next;
        }
        assert_eq!(phase, DragPhase::Settle);
        assert!(phase.aim().is_none());
        assert!(!phase.owns_button());
    }
    #[test]
    fn right_drag_precedes_flick_and_keeps_power() {
        for power in [-4000, -1500, -100, 100, 1500, 4000] {
            assert!(!DragPhase::Settle.owns_button());
            let (prime, phase, delay) = DragPhase::Held.movement(power).unwrap();
            assert_eq!(prime, 12 * power.signum());
            assert!(delay >= 30 && phase.owns_button());
            let (flick, phase, delay) = phase.movement(power - prime).unwrap();
            assert_eq!(prime + flick, power);
            assert!(phase.owns_button() && delay >= 45);
            assert!(phase.movement(0).is_none());
            assert!(!DragPhase::Released.owns_button());
        }
    }
    #[test]
    fn synthetic_flicks_use_full_power_once() {
        for r in routes::ROUTES {
            for power in [100, 1500, 4000] {
                let dx = flick_delta(r.turns, power).unwrap();
                assert_eq!(dx.abs(), power);
                assert_eq!(flick_delta(r.turns.map(|x| -x), power), Some(-dx));
            }
        }
        assert_eq!(flick_delta([0, -900, 600, 0, 0], 1500), Some(-1500));
        assert_eq!(flick_delta([0, 3, -7, 0, 0], 1500), None);
    }
    #[test]
    fn dash_pool_refills_together_after_last_and_preserves_direction() {
        let mut d = Dashes::default();
        assert_eq!(d.status(0), (3, 0));
        d.sent(100, VK_A);
        assert!(!d.allowed(101, VK_A));
        assert!(d.allowed(101, VK_D));
        d.sent(900, VK_D);
        assert_eq!(d.status(1000), (1, 29));
        assert!(d.allowed(1600, VK_A));
        d.sent(1600, VK_A);
        assert_eq!(d.status(3100), (0, 15));
        assert!(!d.allowed(4599, VK_D));
        assert_eq!(d.status(4600), (3, 0));
        assert!(!d.allowed(4600, VK_A));
        d.sent(4600, VK_D);
        assert_eq!(d.status(4600), (2, 30));
        assert_eq!(d.total, 4);
    }
    #[test]
    fn planned_dashes_use_alternating_held_keys_and_respect_shared_budget() {
        let mut s = Sprint::default();
        let mut held = None;
        let mut history = Vec::new();
        for now in (0..120000).step_by(16) {
            while let Some(event) = s.advance(now) {
                match event {
                    Event::Key(k @ (VK_A | VK_D), true) => held = Some(k),
                    Event::Key(VK_A | VK_D, false) => held = None,
                    Event::Key(VK_Q, true) => {
                        let side = held.unwrap();
                        assert_eq!(s.direction, side);
                        assert!(s.dashes.allowed(now, side));
                        s.dashes.sent(now, side);
                        history.push((now, side));
                    }
                    _ => {}
                }
            }
        }
        assert!(history.len() > 10);
        assert!(history.windows(2).all(|p| p[0].1 != p[1].1));
        assert!(
            history
                .windows(4)
                .all(|p| p.windows(2).any(|q| q[1].0 - q[0].0 >= 3000))
        );
    }
    #[test]
    fn dash_restart_keeps_strafe_through_second_w() {
        let mut s = Sprint::default();
        let mut held = None;
        let mut dash = None;
        let mut first = None;
        let mut check_until = 0;
        let mut restarts = 0;
        for now in 0..300_000 {
            while let Some(event) = s.advance(now) {
                match event {
                    Event::Key(k @ (VK_A | VK_D), down) => {
                        assert!(now >= check_until);
                        if down {
                            assert!(held.replace(k).is_none());
                        } else {
                            assert_eq!(held.take(), Some(k));
                        }
                    }
                    Event::Key(VK_Q, false) => {
                        dash = held.map(|key| (now, key));
                    }
                    Event::Key(VK_W, true) if dash.is_some() => {
                        let (up, key) = dash.unwrap();
                        assert_eq!(held, Some(key));
                        if let Some(start) = first.take() {
                            assert_eq!(now - start, 80);
                            check_until = now + 90;
                            restarts += 1;
                            dash = None;
                        } else {
                            assert!(now >= up + 220);
                            first = Some(now);
                        }
                    }
                    _ => {}
                }
            }
        }
        assert!(restarts > 100);
    }
    #[test]
    fn repeated_sprints_with_timer_jitter() {
        for tick in [1, 16, 20, 31, 32] {
            let mut s = Sprint::default();
            let mut times = Vec::new();
            let mut dash_end = None;
            let mut held = Vec::new();
            for now in (0..12000).step_by(tick) {
                while let Some(ev) = s.advance(now) {
                    if let Event::Key(key, down) = ev {
                        if down {
                            if matches!(key, VK_S | VK_UP | VK_DOWN) {
                                assert_eq!(times.len() % 4, 0);
                            }
                            held.push(key);
                        } else {
                            held.retain(|&k| k != key);
                        }
                        if key == VK_Q && !down {
                            dash_end = Some(now);
                        }
                        if key == VK_W {
                            let n = times.len();
                            if n % 4 == 2 {
                                assert!((50..=110).contains(&(now - times[n - 2])));
                                assert!(now - times[n - 1] >= 50);
                            } else if n > 0 && n % 4 == 0 {
                                if let Some(end) = dash_end.take() {
                                    assert!(now - end >= 220);
                                }
                                assert!(now - times[n - 1] >= 120);
                                assert!(!held.contains(&VK_Q));
                                assert!(!(held.contains(&VK_A) && held.contains(&VK_D)));
                            }
                            times.push(now);
                        }
                    }
                }
            }
            assert!(times.len() >= 32);
        }
    }
    #[test]
    fn solo_suspends_combat_without_changing_preferences() {
        let mut c = Combat::load(std::env::temp_dir().join("mighty-rust-solo-combat-test"));
        c.cfg.escape = true;
        c.cfg.log = LogMode::Close;
        c.detector.hp = Some(8);
        c.sent_close = true;
        c.response = Response::Close;
        c.suspend();
        assert_eq!(c.response, Response::Normal);
        assert!(c.alert().is_none() && !c.evading() && !c.sent_close);
        assert!(c.cfg.escape && c.cfg.log == LogMode::Close);
        c.response = Response::Run;
        c.sprint.round = 6;
        c.suspend();
        assert!(c.movement().is_none() && !c.evading());
    }
    #[test]
    fn low_hp_damage_trail_is_excluded() {
        let mut f = Frame(vec![0; WIDTH * HEIGHT]);
        for y in [90, 98] {
            f.0[y * WIDTH + 20..y * WIDTH + 152].fill(0x9e3f3f);
        }
        for y in [108, 110, 112] {
            f.0[y * WIDTH + 18..y * WIDTH + 42].fill(0xf88d43);
            f.0[y * WIDTH + 42..y * WIDTH + 135].fill(0xa23d3d);
            f.0[y * WIDTH + 135..y * WIDTH + 256].fill(0x444444);
        }
        assert_eq!(detect(&f), sample(10));
        f.0.fill(0);
        assert_eq!(detect(&f), None);
    }
    #[test]
    #[ignore = "local user-supplied HUD samples"]
    fn combat_screenshots() {
        for (id, combat, range) in [
            ("c7f27", true, 98..=100),
            ("6518b", true, 54..=56),
            ("ea5be", false, 98..=100),
        ] {
            let mut f = Frame(vec![0; WIDTH * HEIGHT]);
            let bytes = fs::read(format!("target/{id}-hp.rgb")).unwrap();
            for (i, p) in bytes.as_chunks::<3>().0.iter().enumerate() {
                f.0[i / 270 * WIDTH + i % 270] = u32::from_be_bytes([0, p[0], p[1], p[2]]);
            }
            let read = detect(&f).unwrap();
            println!("{id}: {read:?}");
            assert_eq!(read.red, combat);
            assert!(range.contains(&read.hp));
        }
    }
}

#[test]
fn absolute_camera_motion() {
    for size in [800, 1080, 1366, 1920, 3840] {
        assert_eq!(normalized(-1, size), None);
        assert_eq!(normalized(size, size), None);
        for pixel in 0..size {
            assert_eq!(normalized(pixel, size).unwrap() * size / 65536, pixel);
        }
    }
}

#[test]
fn movement_readout_keeps_last_step_on_stop() {
    let mut combat = Combat::load(std::env::temp_dir().join("mighty-rust-readout-test"));
    combat.start_test(Test::Movement);
    while combat.sprint.advance(0).is_some() {}
    let (_, dir, phase) = combat.movement().unwrap();
    assert_eq!(phase, "W tap");
    while combat.sprint.advance(30).is_some() {}
    assert_eq!(combat.movement(), Some((1, dir, "W gap")));
    let next = combat.sprint.next;
    while combat.sprint.advance(next).is_some() {}
    assert_eq!(combat.movement(), Some((1, dir, "W hold")));
    combat.end_test("Stopped by input");
    assert!(combat.result.contains(&format!("#1 {dir} - W hold")));
    assert_eq!(combat.movement(), None);
}

#[test]
fn movement_test_waits_for_collapse() {
    let mut combat = Combat::load(std::env::temp_dir().join("mighty-rust-movement-test"));
    combat.start_test(Test::Movement);
    assert!(combat.tick(std::ptr::null_mut(), false, false));
    assert!(combat.testing());
    combat.started = Instant::now() - std::time::Duration::from_secs(1);
    assert!(combat.tick(std::ptr::null_mut(), false, false));
    assert!(!combat.testing());
    assert_eq!(combat.result, "Stopped - panel open");
}

#[test]
fn turn_power_compatible_with_older_configs() {
    assert_eq!(Config::parse("true false 80 10").unwrap().power, 1500);
    assert_eq!(Config::parse("true false 80 10 2100").unwrap().power, 2100);
}

#[test]
fn isolated_combat_tests_preserve_preferences() {
    let mut c = Combat::load(std::env::temp_dir().join("mighty-rust-test-actions"));
    let flags = c.roster.enabled;
    for mode in [Test::RunList, Test::List, Test::Movement, Test::Turn] {
        c.start_test(mode);
        assert_eq!(c.seconds(), if mode.scans() { 45 } else { 10 });
        c.end_test("Stopped");
        assert!(!c.testing());
        assert_eq!(c.roster.enabled, flags);
    }
}

#[test]
fn defer_capture_until_double_tap_finishes() {
    let mut c = Combat::load(std::env::temp_dir().join("mighty-rust-test-actions"));
    c.scan = 5;
    while c.sprint.advance(0).is_some() {}
    assert!(!c.scan_due(12));
    c.sprint.advance(30);
    assert!(!c.scan_due(61));
    let next = c.sprint.next;
    c.sprint.advance(next);
    assert!(c.scan_due(next));
}

#[test]
fn full_stamina_retries_without_dash() {
    let mut c = Combat::load(std::env::temp_dir().join("mighty-rust-test-actions"));
    c.sprint.round = 1;
    c.sprint.recover_until = 1970;
    c.update_stamina(Some(100), 100);
    c.update_stamina(Some(100), 1900);
    assert!(c.sprint.retry_forward);
    assert!(c.sprint.advance(1969).is_none());
    assert_eq!(c.sprint.advance(1970), Some(Event::Key(VK_W, true)));
    assert!(
        !c.sprint
            .queue
            .iter()
            .any(|(_, e)| matches!(e, Event::Key(VK_Q, true)))
    );
}

#[test]
fn legacy_evasion_preferences_preserve_only_player_list() {
    let dir = std::env::temp_dir().join(format!("mighty-rust-evasion-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("evasion.txt");
    for value in [false, true] {
        std::fs::write(&file, format!("true {value}")).unwrap();
        let mut c = Combat::load(dir.clone());
        assert_eq!(c.roster.enabled, value);
        c.save();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            format!("false {value}")
        );
    }
    std::fs::remove_file(file).unwrap();
    std::fs::remove_file(dir.join("combat.txt")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn critical_stop_is_distinct_from_closing_roblox() {
    for (value, mode, expected) in [
        ("false", LogMode::Off, Response::Normal),
        ("stop", LogMode::Stop, Response::Stop),
        ("true", LogMode::Close, Response::Close),
    ] {
        let cfg = Config::parse(&format!("false {value} 80 10")).unwrap();
        assert_eq!(cfg.log, mode);
        assert_eq!(mode.saved(), value);
        let mut d = Detector::default();
        let sample = Some(Reading { red: true, hp: 10 });
        assert_eq!(d.update(sample, cfg), Response::Normal);
        assert_eq!(d.update(sample, cfg), Response::Normal);
        assert_eq!(d.update(sample, cfg), expected);
        assert_eq!(d.update(None, cfg), Response::Normal);
    }
}
