use crate::{
    HWND,
    eat::{
        vision::{Frame, Point},
        windows::{self, Pending},
    },
    recording::{capture::Area, desktop::Stream},
};
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

// Thresholded rows from the supplied hotbar and prompt screenshots.
const TOOL: [u64; 20] = [
    0x2000001e0005003c,
    0x100040100,
    0x3c71c7800e453304,
    0x228a288c01011118,
    0x228a2810111d1100,
    0x2208288001251100,
    0x3c71c79e0e45133c,
    0x0,
    0x0,
    0x0,
    0x0,
    0x200001f000,
    0x0,
    0x78f27c1dc4000,
    0x4412442044000,
    0x402042c44000,
    0x4402042044000,
    0x7802042444000,
    0x4000000000000,
    0x3800000000000,
];
const NEAR: [u64; 8] = [
    0x4400000000020006,
    0x400000000020029,
    0x5d9d58636663bb22,
    0x5555688142a2aa24,
    0x545568c166a2ab28,
    0x555568a152a2aaa9,
    0x559598e176a3aba6,
    0x80000000000,
];
// Match the middle of the instruction. The shop price can overlap "Hit the bag".
const HIT: [u64; 8] = [
    0x80,
    0x0,
    0x79c3c70e07473881,
    0x224488004488082,
    0xf3e0481e00508283,
    0x8800481100508280,
    0x8824489100488080,
    0xf9c3c71600473883,
];

// Pack a thresholded row once, then compare 64 possible alignments with
// a pair of machine words. Slicing once also removes per-pixel bounds tests.
#[inline]
fn row(frame: &Frame, x: i32, y: i32, red: bool) -> u64 {
    let offset = (y * 800 + x) as usize;
    let mut word = 0;
    for (i, &px) in frame.0[offset..offset + 64].iter().enumerate() {
        let r = (px >> 16) & 255;
        let g = (px >> 8) & 255;
        let hit = if red {
            r > 135 && r > g + 45
        } else {
            r > 140 && g > 140 && (px & 255) > 140
        };
        word |= u64::from(hit) << i;
    }
    word
}
fn matches(frame: &Frame, x: i32, y: i32, pattern: &[u64], red: bool, limit: u32) -> bool {
    let mut diff = 0;
    for (i, bits) in pattern.iter().enumerate() {
        diff += (row(frame, x, y + i as i32, red) ^ bits).count_ones();
        if diff > limit {
            return false;
        }
    }
    true
}
fn tool(frame: &Frame, center: i32) -> bool {
    (514..=520).any(|y| (-3..=3).any(|dx| matches(frame, center - 32 + dx, y, &TOOL, false, 46)))
}
fn prompt(frame: &Frame, red: bool) -> bool {
    // Typical 800x599 anchors on the warning banner and above the hotbar.
    // Keep the previous search extent for shifted text and other UI layouts.
    let (pat, xs, ys) = if red {
        (&NEAR, 302..386, 332..406)
    } else {
        (&HIT, 366..430, 466..501)
    };
    let search = |xs: std::ops::Range<i32>, ys: std::ops::Range<i32>| {
        let min_ink = pat[2].count_ones() - 7;
        let min_bg = pat[2].count_zeros() - 7;
        for y in ys {
            let mut first = row(frame, xs.start, y + 2, red);
            for x in xs.clone().step_by(64) {
                let second = row(frame, x + 64, y + 2, red);
                let n = first.count_ones() + second.count_ones();
                // No 64-pixel span here could be within seven changed pixels.
                if (min_ink..=128 - min_bg).contains(&n) {
                    let mut pair = (u128::from(second) << 64) | u128::from(first);
                    for i in x..(x + 64).min(xs.end) {
                        if ((pair as u64) ^ pat[2]).count_ones() <= 7
                            && matches(frame, i, y, pat, red, 26)
                        {
                            return true;
                        }
                        pair >>= 1;
                    }
                }
                first = second;
            }
        }
        false
    };
    search(xs.clone(), ys.clone())
        || search(130..xs.start, ys.clone())
        || search(xs.end..521, ys.clone())
        || search(130..521, 0..ys.start)
        || search(130..521, ys.end..592)
}
// Scale the glove silhouette against the width of each red horizontal run.
// Require the blue-grey cuff below the left lobe and dark bag around it.
fn glove(frame: &Frame) -> bool {
    // Most gloves appear over the bag near the character. Keep the outer
    // bands for shifted camera angles and small or zoomed-in gloves.
    [
        (210..591, 125..398),
        (12..210, 125..398),
        (591..788, 125..398),
        (12..788, 50..125),
        (12..788, 398..490),
    ]
    .into_iter()
    .any(|(xs, ys)| glove_in(frame, xs, ys))
}
fn glove_in(frame: &Frame, xs: std::ops::Range<i32>, ys: std::ops::Range<i32>) -> bool {
    let red = |x, y| {
        let (r, g, b) = frame.rgb(x, y);
        r >= 120 && r > 2 * g && r > 2 * b && g > 24 && (g - b).abs() < 40
    };
    for y in ys.step_by(3) {
        let mut x = xs.start;
        while x < xs.end {
            if !red(x, y) {
                x += 3;
                continue;
            }
            let mut left = x;
            while left > 0 && red(left - 1, y) {
                left -= 1
            }
            while x < 800 && red(x, y) {
                x += 1
            }
            let w = x - left;
            if !(10..=120).contains(&w) || left < w / 2 || x + w / 2 >= 800 || y < w || y + w >= 599
            {
                continue;
            }
            let at = |dx: i32, dy: i32| (left + w * dx / 25, y + w * dy / 25);
            let shape = [
                (5, -4),
                (12, -4),
                (19, -4),
                (6, 5),
                (13, 6),
                (19, 5),
                (15, 10),
            ];
            if shape
                .iter()
                .filter(|&&(a, b)| {
                    let (i, j) = at(a, b);
                    red(i, j)
                })
                .count()
                < 6
            {
                continue;
            }
            let cuff = [(1, 12), (5, 13), (8, 15), (6, 17)];
            let gray = cuff
                .iter()
                .filter(|&&(a, b)| {
                    let (i, j) = at(a, b);
                    let (r, g, b) = frame.rgb(i, j);
                    b >= 44 && b > r && g >= r && b - g < 45 && b - r < 65
                })
                .count();
            if gray < 2 {
                continue;
            }
            let dark = [(-3, 0), (28, 0), (21, 14), (12, -14)];
            if dark
                .iter()
                .filter(|&&(a, b)| {
                    let (i, j) = at(a, b);
                    let (r, g, b) = frame.rgb(i, j);
                    r.max(g).max(b) < 75
                })
                .count()
                >= 3
            {
                return true;
            }
        }
    }
    false
}

#[derive(Default)]
struct Round {
    sent: u32,
    step: usize,
    ready: Option<Instant>,
    clear_since: Option<Instant>,
    latched: bool,
    queued: bool,
    style_lost: Option<Instant>,
}
impl Round {
    fn action(&mut self, now: Instant, visible: bool, delays: [u64; 5]) -> Option<bool> {
        // Only a fresh glove starts a string. Once started, follow all four
        // intervals in order, even if a frame arrives late or a cue flickers.
        if visible {
            self.clear_since = None;
            if !self.latched && self.step == 0 {
                self.queued = true;
            }
            self.latched = true;
        } else if now.duration_since(*self.clear_since.get_or_insert(now))
            >= Duration::from_millis(30)
        {
            self.latched = false;
        }
        if self.ready.is_some_and(|due| now < due) {
            return None;
        }
        if self.step == 4 {
            self.step = 0;
            self.sent += 1;
            self.ready = Some(now + Duration::from_millis(delays[4]));
            return Some(true);
        }
        if self.step == 0 && !self.queued {
            return None;
        }
        self.queued = false;
        self.ready = Some(now + Duration::from_millis(delays[self.step]));
        self.step += 1;
        self.sent += 1;
        Some(false)
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Phase {
    #[default]
    Idle,
    Inspect,
    Aiming,
    Bought,
    Selected,
    Used,
    Combat,
    Punching,
    Clear,
}
// Fixed point in 1/100000 of a percentage point. Avoid an extra session
// from binary rounding when the remaining fatigue is an exact multiple.
const UNIT: u32 = 100_000;
#[derive(Default, Clone, Copy)]
pub struct Fatigue {
    pub current: Option<u32>,
    pub gain: Option<u32>,
    pub high: bool,
    average_ms: u64,
}
impl Fatigue {
    // Preserve older saved samples for compatibility. Only the live HUD
    // reading is used when deciding whether to buy another tool.
    fn load(s: &str) -> Option<Self> {
        let parts = s.split_whitespace().collect::<Vec<_>>();
        match parts.as_slice() {
            ["v2", current, gain, target, avg] => {
                let read = |raw: &str| {
                    if raw == "-" {
                        Some(None)
                    } else {
                        raw.parse::<u32>()
                            .ok()
                            .filter(|n| *n <= 100 * UNIT)
                            .map(Some)
                    }
                };
                let gain = read(gain)?;
                if gain == Some(0) {
                    return None;
                }
                Some(Self {
                    current: read(current)?,
                    gain,
                    high: match *target {
                        "65" => false,
                        "85" => true,
                        _ => return None,
                    },
                    average_ms: avg.parse::<u64>().ok()?.min(3_600_000),
                })
            }
            // Convert a completed sample from the old start/count/end format.
            [start, count, end] => {
                let start = start.parse::<u32>().ok()?;
                let end = end.parse::<u32>().ok()?;
                let count = count.parse::<u32>().ok()?;
                if end > 10000 || start > end || count == 0 {
                    return None;
                }
                let gain = ((end - start) * 1000 + count / 2) / count;
                Some(Self {
                    current: Some(end * 1000),
                    gain: (gain > 0).then_some(gain),
                    ..Self::default()
                })
            }
            _ => None,
        }
    }
    pub fn goal(self) -> u32 {
        if self.high { 85 } else { 65 }
    }
    pub fn remaining(self) -> Option<u32> {
        let gap = (self.goal() * UNIT).saturating_sub(self.current?);
        if gap == 0 {
            return Some(0);
        }
        Some(gap.div_ceil(self.gain?))
    }
}
pub struct Speed {
    desktop: Stream,
    pub live: crate::overlay::fatigue::Live,
    pub fatigue: Fatigue,
    pub spot: Option<Point>,
    pub preview: bool,
    pub message: &'static str,
    path: PathBuf,
    phase: Phase,
    pending: Option<Pending>,
    next: Instant,
    deadline: Instant,
    misses: u8,
    retried_start: bool,
    empty_since: Option<Instant>,
    saw_prompt: bool,
    pub delays: [u64; 5],
    pub edit: Option<(usize, String)>,
    round: Round,
    rounds: u32,
    last: u32,
    round_until: Option<Instant>,
    session_start: Instant,
    pub eating: bool,
}
const DEFAULT_DELAYS: [u64; 5] = [1050, 1050, 1050, 1050, 250];
fn valid_delay(index: usize, ms: u64) -> bool {
    if index == 4 {
        ms <= 9999
    } else {
        (50..=1500).contains(&ms)
    }
}
impl Speed {
    pub fn load(dir: PathBuf) -> Self {
        let path = dir.join("strike-speed.txt");
        let spot = crate::shop::load(&path);
        let delays = fs::read_to_string(dir.join("speed-delays.txt"))
            .ok()
            .and_then(|s| {
                let mut values: Vec<u64> = s
                    .split_whitespace()
                    .map(str::parse)
                    .collect::<Result<_, _>>()
                    .ok()?;
                if values.len() == 4 {
                    values.push(DEFAULT_DELAYS[4]);
                }
                if !values.iter().enumerate().all(|(i, &ms)| valid_delay(i, ms)) {
                    return None;
                }
                values.try_into().ok()
            })
            .unwrap_or(DEFAULT_DELAYS);
        Self {
            desktop: Stream::default(),
            live: Default::default(),
            fatigue: fs::read_to_string(dir.join("speed-fatigue.txt"))
                .ok()
                .and_then(|s| Fatigue::load(&s))
                .unwrap_or_default(),
            delays,
            edit: None,
            round: Round::default(),
            rounds: 0,
            last: 0,
            round_until: None,
            session_start: Instant::now(),
            eating: false,
            spot,
            path,
            preview: false,
            message: "",
            phase: Phase::Idle,
            pending: None,
            next: Instant::now(),
            deadline: Instant::now(),
            misses: 0,
            retried_start: false,
            empty_since: None,
            saw_prompt: false,
        }
    }
    pub fn save(&mut self, p: Option<Point>) {
        self.message = crate::shop::save(&self.path, &mut self.spot, p);
    }
    fn save_fatigue(&mut self, f: Fatigue) -> bool {
        let field = |n: Option<u32>| n.map_or_else(|| "-".to_owned(), |v| v.to_string());
        let value = format!(
            "v2 {} {} {} {}",
            field(f.current),
            field(f.gain),
            f.goal(),
            f.average_ms
        );
        if fs::write(self.path.with_file_name("speed-fatigue.txt"), value).is_err() {
            self.message = "Could not save fatigue";
            return false;
        }
        self.fatigue = f;
        true
    }
    pub fn goal(&mut self, high: bool) {
        self.message = "";
        self.save_fatigue(Fatigue {
            high,
            ..self.fatigue
        });
    }
    pub fn progress(&self) -> Fatigue {
        Fatigue {
            current: self.live.value.map(|v| v * 1000),
            gain: self
                .live
                .gain()
                .map(|g| (g * UNIT as f64).round().max(1.) as u32),
            ..self.fatigue
        }
    }
    pub fn eta(&self) -> String {
        let Some(left) = self.progress().remaining() else {
            return "—".into();
        };
        let ms = if self.fatigue.average_ms == 0 {
            4 * self.delays.iter().sum::<u64>()
        } else {
            self.fatigue.average_ms
        };
        crate::stats::clock((ms * u64::from(left)).div_ceil(1000) * 1000)
    }
    pub fn key(&mut self, key: u16) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let Some((index, digits)) = &mut self.edit else {
            return;
        };
        match key {
            VK_ESCAPE => self.edit = None,
            VK_RETURN | VK_TAB => {
                let next = *index + 1;
                if self.commit() && key == VK_TAB && next < self.delays.len() {
                    self.edit = Some((next, String::new()));
                }
            }
            VK_BACK => {
                digits.pop();
            }
            0x30..=0x39 | VK_NUMPAD0..=VK_NUMPAD9 if digits.len() < 4 => {
                digits.push((b'0' + (key % 16) as u8) as char)
            }
            _ => {}
        }
    }
    pub fn commit(&mut self) -> bool {
        let Some((index, digits)) = self.edit.take() else {
            return true;
        };
        if digits.is_empty() {
            return true;
        }
        if index >= self.delays.len() {
            return false;
        }
        let Some(ms) = digits
            .parse::<u64>()
            .ok()
            .filter(|&v| valid_delay(index, v))
        else {
            self.message = "Use 50–1500 ms. Previous value kept.";
            return false;
        };
        let mut updated = self.delays;
        updated[index] = ms;
        self.save_delays(updated)
    }
    pub fn custom_delays(&self) -> bool {
        self.delays != DEFAULT_DELAYS
    }
    pub fn reset_delays(&mut self) {
        self.edit = None;
        self.save_delays(DEFAULT_DELAYS);
    }
    fn save_delays(&mut self, updated: [u64; 5]) -> bool {
        let [a, b, c, d, cooldown] = updated;
        if fs::write(
            self.path.with_file_name("speed-delays.txt"),
            format!("{a} {b} {c} {d} {cooldown}"),
        )
        .is_err()
        {
            self.message = "Could not save timings";
            return false;
        }
        if self.delays != updated && self.fatigue.average_ms != 0 {
            self.save_fatigue(Fatigue {
                average_ms: 0,
                ..self.fatigue
            });
        }
        self.delays = updated;
        self.message = "Punch timing saved";
        true
    }
    fn last_result(&self) -> String {
        let status = match self.last.cmp(&20) {
            std::cmp::Ordering::Equal => "Valid",
            std::cmp::Ordering::Less => "Under",
            std::cmp::Ordering::Greater => "Over",
        };
        format!("Last {} · {status}", self.last)
    }
    pub fn count_label(&self) -> String {
        let current = format!("R{} · {}/20 sent", self.rounds + 1, self.round.sent);
        if self.rounds == 0 {
            current
        } else {
            format!("{current} · {}", self.last_result())
        }
    }
    pub fn result(&self) -> String {
        if self.round.sent > 0 {
            format!("{} · {}/20 sent", self.message, self.round.sent)
        } else if self.rounds > 0 {
            format!("{} · {}", self.message, self.last_result())
        } else {
            self.message.to_owned()
        }
    }
    pub fn can_eat(&self) -> bool {
        self.pending.is_none()
            && self.round.step == 0
            && matches!(self.phase, Phase::Inspect | Phase::Punching)
            && Instant::now() >= self.next
    }
    pub fn running(&self) -> bool {
        self.phase != Phase::Idle
    }
    pub fn starting(&self) -> bool {
        self.phase == Phase::Inspect
            && self.rounds == 0
            && self.misses == 0
            && Instant::now() < self.next
    }
    pub fn start(&mut self, preview: bool) {
        self.session_start = Instant::now();
        if !preview {
            self.live.begin();
        }
        self.preview = preview;
        self.retried_start = false;
        self.rounds = 0;
        self.last = 0;
        self.eating = false;
        self.inspect();
    }
    fn inspect(&mut self) {
        self.empty_since = None;
        self.round = Round::default();
        self.round_until = None;
        self.misses = 0;
        self.phase = Phase::Inspect;
        self.message = "Checking slot 2";
        self.next = Instant::now() + Duration::from_millis(450);
        self.deadline = self.next + Duration::from_secs(3);
    }
    pub fn stop(&mut self, msg: &'static str) {
        self.eating = false;
        self.pending = None;
        self.preview = false;
        self.phase = Phase::Idle;
        self.desktop = Stream::default();
        self.message = msg;
    }
    fn issue(&mut self, action: Option<Pending>, phase: Phase, message: &'static str) {
        if action.is_none() {
            self.stop("Input blocked");
            return;
        }
        self.phase = phase;
        self.pending = action;
        self.message = message;
        self.deadline = Instant::now() + Duration::from_secs(5);
    }
    // Using a tool can cancel an earlier session. Only restart after
    // sustained empty readings without a start prompt, once per round.
    fn observe_start(&mut self, now: Instant, empty: bool, has_prompt: bool) {
        self.saw_prompt |= has_prompt;
        if !empty || self.saw_prompt {
            self.empty_since = None;
            self.misses = 0;
            return;
        }
        self.misses = self.misses.saturating_add(1);
        let since = *self.empty_since.get_or_insert(now);
        if self.misses < 4 || now.duration_since(since) < Duration::from_millis(1500) {
            return;
        }
        if self.retried_start {
            self.stop("Tool disappeared twice. Check training.");
        } else if self.spot.is_none() {
            self.stop("Tool gone. Set a buy spot to restart.");
        } else {
            self.retried_start = true;
            self.inspect();
            self.message = "Restarting training";
        }
    }
    fn observe_tool(&mut self, present: bool) -> bool {
        if present {
            self.misses = 0;
            return true;
        }
        self.misses += 1;
        if self.misses >= 4 {
            if self.round.sent == 0 {
                self.stop("Tool lost before first M1");
            } else {
                self.retried_start = false;
                self.last = self.round.sent;
                self.rounds += 1;
                let elapsed = self.session_start.elapsed().as_millis() as u64;
                self.session_start = Instant::now();
                self.round = Round::default();
                self.live.after_unit();
                self.fatigue.average_ms = if self.rounds == 1 {
                    elapsed
                } else {
                    (3 * self.fatigue.average_ms + elapsed) / 4
                };
                self.inspect();
                self.message = "Round done. Checking tool";
            }
        }
        false
    }
    fn after_fatigue(&mut self, reading: Result<(), &'static str>) -> bool {
        if let Err(reason) = reading {
            self.stop(reason);
        } else if self.live.reached(self.fatigue.goal()) {
            self.stop(if self.fatigue.high {
                "85% fatigue goal reached"
            } else {
                "65% fatigue goal reached"
            });
        } else {
            self.inspect();
            return true;
        }
        false
    }
    pub fn tick(&mut self, game: HWND) {
        if !self.preview && self.live.waiting() {
            self.message = "Checking fatigue";
            let Some(result) = self.live.poll(game) else {
                return;
            };
            if !self.after_fatigue(result) {
                return;
            }
        }
        if let Some(p) = &mut self.pending {
            match p.poll(game) {
                None => return,
                Some(false) => {
                    if self.phase == Phase::Punching {
                        self.round.sent -= 1;
                    }
                    self.stop(if self.phase == Phase::Aiming {
                        "Cursor missed buy spot. Unlock mouse and retry."
                    } else {
                        "Input interrupted"
                    });
                    return;
                }
                Some(true) => {
                    self.pending = None;
                    if self.phase == Phase::Aiming {
                        if self.preview {
                            self.stop("Preview reached buy spot. No click sent.");
                            return;
                        }
                        self.phase = Phase::Bought;
                        self.message = "Clicked. Checking slot 2";
                        self.deadline = Instant::now() + Duration::from_secs(5);
                    }
                }
            }
        }
        let now = Instant::now();
        if now < self.next {
            return;
        }
        if self.eating {
            self.deadline = now + Duration::from_secs(3);
            self.eating = false;
        }
        self.next = now
            + Duration::from_millis(if self.phase == Phase::Punching {
                16
            } else {
                80
            });
        if self.round_until.is_some_and(|t| now >= t) {
            self.stop("Tool still present. Check training.");
            return;
        }
        if now >= self.deadline {
            self.stop(match self.phase {
                Phase::Bought => "Purchase unconfirmed. Check slot 2.",
                Phase::Selected => "Slot 2 equip not confirmed",
                Phase::Used => "No training prompt detected",
                Phase::Combat => "Slot 1 not confirmed",
                Phase::Clear => "Unequip not confirmed",
                _ => "Hotbar unreadable",
            });
            return;
        }
        // Only use the visible game for an already equipped, confirmed training
        // tool. Any transition or apparent tool loss must use a window capture.
        let fast = if self.phase == Phase::Punching {
            self.desktop.inspect(game, Area::CLIENT, |pixels| {
                let frame = Frame::from_bgra(pixels);
                let bar = frame.hotbar_view();
                (!bar.inventory
                    && bar.equipped() == Some(0)
                    && bar
                        .slots
                        .get(1)
                        .is_some_and(|s| !s.empty && tool(&frame, s.center.0)))
                .then_some((frame, bar))
            })
        } else {
            None
        };
        let confirmed = fast.is_some();
        let Some((f, v)) = fast.or_else(|| {
            let frame = windows::capture(game)?;
            let bar = frame.hotbar_view();
            Some((frame, bar))
        }) else {
            self.empty_since = None;
            return;
        };
        if self.phase != Phase::Punching && prompt(&f, true) {
            self.stop("Stand near a punching bag");
            return;
        }
        if v.inventory {
            self.stop("Close inventory first");
            return;
        }
        if v.slots.is_empty() {
            self.empty_since = None;
            return;
        }
        let present = confirmed
            || v.slots
                .get(1)
                .is_some_and(|slot| !slot.empty && tool(&f, slot.center.0));
        if self.preview
            && (present || v.equipped().is_some() || v.slots.get(1).is_some_and(|s| !s.empty))
        {
            self.stop("Preview needs an empty slot 2 and no tool equipped");
            return;
        }
        if matches!(self.phase, Phase::Combat | Phase::Punching) {
            // A bad text match on an occupied slot is not evidence of a sale.
            if !present && v.slots.get(1).is_some_and(|s| !s.empty) {
                self.misses = 0;
                return;
            }
            if !self.observe_tool(present) {
                return;
            }
            if v.equipped() != Some(0) {
                if self.phase == Phase::Punching
                    && now.duration_since(*self.round.style_lost.get_or_insert(now))
                        >= Duration::from_millis(400)
                {
                    self.stop("Fighting style unequipped");
                }
                return;
            }
            self.round.style_lost = None;
            self.phase = Phase::Punching;
            self.deadline = now + Duration::from_secs(2);
            if self.round.step == 0 && self.round.ready.is_none_or(|due| now >= due) {
                self.message = "Watching for glove";
            }
            if let Some(heavy) = self.round.action(now, glove(&f), self.delays) {
                self.pending = Pending::punch(game, heavy);
                if self.pending.is_none() {
                    self.round.sent -= 1;
                    self.stop("Punch input blocked");
                } else {
                    self.message = [
                        "M2 · Right click",
                        "M1 · 1/4",
                        "M1 · 2/4",
                        "M1 · 3/4",
                        "M1 · 4/4",
                    ][self.round.step];
                }
            }
            return;
        }
        if self.phase == Phase::Clear {
            if v.equipped().is_none() {
                self.phase = Phase::Inspect;
                self.misses = 0;
            }
            return;
        }
        let has_prompt = (present || self.phase == Phase::Used) && prompt(&f, false);
        if present && has_prompt {
            self.misses = 0;
            self.round_until = Some(now + Duration::from_secs(90));
            if v.equipped() == Some(0) {
                self.phase = Phase::Combat;
                self.deadline = now + Duration::from_secs(3);
            } else {
                self.issue(
                    Pending::key(game, b'1' as u16),
                    Phase::Combat,
                    "Equipping combat",
                );
            }
            return;
        }
        if self.phase == Phase::Used {
            // A one-slot bar is normal when the last item disappears.
            let empty = !present && v.slots.get(1).is_none_or(|s| s.empty);
            self.observe_start(now, empty, has_prompt);
            return;
        }
        if present {
            let slot = &v.slots[1];
            if slot.selected {
                self.saw_prompt = false;
                self.misses = 0;
                self.empty_since = None;
                self.issue(
                    Pending::mouse(game, (400, 310), None),
                    Phase::Used,
                    "Starting training",
                );
            } else if self.phase != Phase::Selected {
                self.issue(
                    Pending::key(game, b'2' as u16),
                    Phase::Selected,
                    "Equipping slot 2",
                );
            }
            return;
        }
        if self.phase != Phase::Inspect {
            return;
        }
        if v.slots.get(1).is_some_and(|s| !s.empty) {
            self.stop("Check item in slot 2");
            return;
        }
        self.misses += 1;
        if self.misses < 3 {
            return;
        }
        if let Some(spot) = self.spot {
            if let Some(i) = v.equipped() {
                self.issue(
                    Pending::key(game, b"1234567890"[i] as u16),
                    Phase::Clear,
                    "Unequipping",
                );
                return;
            }
            let Some(input) = Pending::buy(game, spot, self.preview) else {
                self.stop("Buy spot blocked. Check window and mouse.");
                return;
            };
            self.issue(
                Some(input),
                Phase::Aiming,
                if self.preview {
                    "Previewing buy spot"
                } else {
                    "Aiming at buy spot"
                },
            );
        } else {
            self.stop("Set a buy spot first");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read_fatigue(s: &mut Speed, sample: Option<u32>) -> bool {
        assert!(s.live.waiting());
        let result = s.live.accept(sample);
        assert!(!s.live.waiting());
        s.after_fatigue(result)
    }
    #[test]
    fn fatigue_goal_stops_before_rebuy_and_persists() {
        let dir = std::env::temp_dir().join(format!("mighty-rust-ss-goals-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        // An old manual estimate above the goal must not override a fresh reading.
        fs::write(dir.join("speed-fatigue.txt"), "v2 9000000 2000 65 0").unwrap();
        let mut s = Speed::load(dir.clone());
        s.spot = Some((114, 546));
        s.start(false);
        assert!(read_fatigue(&mut s, Some(6495)));
        for (sample, left) in [(6497, 2), (6499, 1), (6501, 0)] {
            s.phase = Phase::Punching;
            s.round.sent = 20;
            s.session_start = Instant::now() - Duration::from_secs(21);
            for _ in 0..4 {
                s.observe_tool(false);
            }
            assert_eq!(read_fatigue(&mut s, Some(sample)), left > 0);
            assert_eq!(s.progress().remaining(), Some(left));
            assert_eq!(s.running(), left > 0);
            if left == 2 {
                assert!(s.eta() == "00:00:42" || s.eta() == "00:00:43");
            }
        }
        assert!(s.message.contains("65%"));
        s.start(false);
        assert!(!read_fatigue(&mut s, Some(6500)));
        assert!(!s.running());
        s.goal(true);
        let mut s = Speed::load(dir.clone());
        assert_eq!(s.fatigue.goal(), 85);
        assert_eq!(s.fatigue.current, Some(9000000));
        assert_eq!(s.fatigue.gain, Some(2000));
        s.start(false);
        assert!(read_fatigue(&mut s, Some(8498)));
        s.phase = Phase::Punching;
        s.round.sent = 20;
        for _ in 0..4 {
            s.observe_tool(false);
        }
        assert!(!read_fatigue(&mut s, Some(8500)));
        assert!(!s.running());
        assert!(s.message.contains("85%"));
        assert_eq!(s.eta(), "00:00:00");
        s.start(false);
        assert!(!read_fatigue(&mut s, None));
        assert!(!s.running());
        assert!(s.message.contains("unreadable"));
        fs::remove_file(dir.join("speed-fatigue.txt")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn fractional_fatigue_is_exact_and_old_samples_convert() {
        let f = Fatigue::load("1 3 7").unwrap();
        assert_eq!(f.current, Some(7000));
        assert_eq!(f.gain, Some(2000));
        assert_eq!(
            Fatigue {
                current: Some(6499997),
                gain: Some(1),
                ..Fatigue::default()
            }
            .remaining(),
            Some(3)
        );
    }
    #[test]
    fn spot_is_client_relative_and_persistent() {
        let dir = std::env::temp_dir().join(format!("mighty-rust-speed-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let mut speed = Speed::load(dir.clone());
        assert_eq!(speed.spot, None);
        assert_eq!(speed.delays, [1050, 1050, 1050, 1050, 250]);
        fs::write(dir.join("speed-delays.txt"), "200 200 200 250").unwrap();
        speed = Speed::load(dir.clone());
        assert!(!crate::shop::valid((-1, 150)) && !crate::shop::valid((800, 599)));
        speed.save(Some((531, 306)));
        assert_eq!(Speed::load(dir.clone()).spot, Some((531, 306)));
        speed.save(None);
        assert_eq!(Speed::load(dir.clone()).spot, None);
        speed.edit = Some((2, String::new()));
        for key in [0x31, 0x30, 0x60, 0x60, 9] {
            speed.key(key);
        }
        assert_eq!(speed.edit, Some((3, String::new())));
        assert!(speed.commit());
        speed.edit = Some((2, String::new()));
        assert!(speed.commit());
        speed.edit = Some((2, "78".into()));
        speed.key(27);
        speed.edit = Some((2, "1501".into()));
        assert!(!speed.commit());
        assert_eq!(speed.delays, [200, 200, 1000, 250, 250]);
        speed.edit = Some((3, String::new()));
        speed.key(9);
        assert_eq!(speed.edit, Some((4, String::new())));
        for key in [52, 48, 48, 48, 13] {
            speed.key(key);
        }
        assert_eq!(speed.delays[4], 4000);
        speed.edit = Some((4, String::new()));
        speed.key(9);
        assert!(speed.edit.is_none());
        assert_eq!(Speed::load(dir.clone()).delays, speed.delays);
        fs::remove_file(dir.join("speed-delays.txt")).unwrap();
        fs::remove_file(speed.path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    #[ignore = "local Roblox screenshots"]
    fn speed_captures() {
        for (id, width, x, y) in [
            ("847fd8", 243, 266, 455),
            ("8368a8", 204, 298, 340),
            ("2eae78", 288, 265, 472),
            ("0a8a0c", 318, 239, 450),
        ] {
            let mut frame = Frame(vec![0; 800 * 599]);
            let bytes = fs::read(format!("target/{id}.raw")).unwrap();
            for (i, b) in bytes.as_chunks::<4>().0.iter().enumerate() {
                frame.0[(y + i / width) * 800 + x + i % width] = u32::from_le_bytes(*b);
            }
            assert!(!glove(&frame));
            assert_eq!(prompt(&frame, true), id == "8368a8", "{id}");
            assert_eq!(
                prompt(&frame, false),
                matches!(id, "2eae78" | "0a8a0c"),
                "{id}"
            );
            assert_eq!(tool(&frame, 400), id != "8368a8", "{id}");
            assert!(!tool(&frame, 330));
            if id != "8368a8" {
                let hud = fs::read("target/1a789.rgb").unwrap();
                for (j, p) in hud.as_chunks::<3>().0.iter().take(800 * 150).enumerate() {
                    frame.0[j] = u32::from_be_bytes([0, p[0], p[1], p[2]]);
                }
                let v = frame.read().unwrap();
                println!("{id}: {:?}", v.slots);
                assert_eq!(v.slots.len(), 3);
                assert_eq!(v.slots[1].selected, matches!(id, "2eae78" | "0a8a0c"));
            }
        }
    }

    #[test]
    fn combo_follows_cues_and_individual_delays() {
        let mut r = Round::default();
        let d = [125, 200, 300, 375, 650];
        let mut now = Instant::now();
        for n in 0..24 {
            assert_eq!(r.action(now, true, d), Some(false));
            assert_eq!(r.action(now + Duration::from_millis(5), true, d), None);
            assert_eq!(r.action(now + Duration::from_millis(10), false, d), None);
            assert_eq!(r.action(now + Duration::from_millis(60), false, d), None);
            now += Duration::from_millis(d[n % 4]);
            assert_eq!(r.action(now - Duration::from_millis(1), false, d), None);
            if n % 4 == 3 {
                assert_eq!(r.action(now, false, d), Some(true));
                assert_eq!(r.action(now + Duration::from_millis(649), true, d), None);
                now += Duration::from_millis(650);
            }
        }
        assert_eq!(r.sent, 30);
        assert_eq!(r.action(now, true, d), Some(false));
        assert_eq!(r.action(now + Duration::from_secs(1), true, d), Some(false));
    }
    #[test]
    fn missed_cues_finish_one_string_then_wait_for_a_new_glove() {
        let mut r = Round::default();
        let t = Instant::now();
        let mut at = |ms, visible| {
            r.action(
                t + Duration::from_millis(ms),
                visible,
                [1000, 1000, 175, 1050, 250],
            )
        };
        assert_eq!(at(0, false), None);
        assert_eq!(at(10, true), Some(false));
        assert_eq!(at(80, false), None);
        assert_eq!(at(130, false), None);
        assert_eq!(at(700, true), None);
        assert_eq!(at(1009, false), None);
        assert_eq!(at(1010, false), Some(false));
        assert_eq!(at(2010, false), Some(false));
        assert_eq!(at(2185, false), Some(false));
        assert_eq!(at(3235, false), Some(true));
        assert_eq!(at(4000, false), None);
        assert_eq!(at(4100, true), Some(false));
        assert_eq!(r.sent, 6);
    }

    #[test]
    fn late_frames_and_flicker_cannot_skip_m2_or_bunch_clicks() {
        let mut r = Round::default();
        let t = Instant::now();
        let mut actions = Vec::new();
        for ms in [
            0, 50, 100, 850, 1000, 1200, 1500, 2000, 2500, 3000, 3999, 4450, 4451, 4500, 4600, 4700,
        ] {
            if let Some(heavy) = r.action(
                t + Duration::from_millis(ms),
                matches!(ms, 0 | 850 | 1500 | 2500 | 4600),
                [1000, 1000, 1000, 1000, 250],
            ) {
                actions.push((ms, heavy));
            }
        }
        assert_eq!(
            actions,
            [
                (0, false),
                (1000, false),
                (2000, false),
                (3000, false),
                (4450, true),
                (4700, false)
            ]
        );
    }

    #[test]
    fn four_combos_are_twenty_inputs_and_only_twenty_is_valid() {
        let mut s = Speed::load(PathBuf::new());
        let mut now = Instant::now();
        for n in 1..=20 {
            let heavy = n % 5 == 0;
            assert_eq!(
                s.round.action(now, n % 5 == 1, [200, 200, 200, 200, 250]),
                Some(heavy)
            );
            assert_eq!(s.round.sent, n);
            now += Duration::from_millis(if heavy { 250 } else { 200 });
        }
        for (n, label) in [(20, "Valid"), (19, "Under"), (21, "Over")] {
            s.phase = Phase::Punching;
            s.round.sent = n;
            for _ in 0..4 {
                s.observe_tool(false);
            }
            assert_eq!(s.round.sent, 0);
            assert!(s.count_label().contains(label));
            assert!(s.result().contains(label));
        }
    }

    #[test]
    fn vanished_start_retries_once_without_counting_a_round() {
        let mut s = Speed::load(PathBuf::new());
        s.spot = Some((114, 546));
        s.phase = Phase::Used;
        let t = Instant::now();
        for ms in [0, 500, 1000, 1500] {
            s.observe_start(t + Duration::from_millis(ms), true, false);
        }
        assert!(s.phase == Phase::Inspect && s.retried_start);
        assert_eq!((s.rounds, s.last), (0, 0));
        s.phase = Phase::Used;
        for ms in [2000, 2500, 3000, 3500] {
            s.observe_start(t + Duration::from_millis(ms), true, false);
        }
        assert!(!s.running());
        s.start(false);
        assert!(!s.retried_start);
    }

    #[test]
    fn prompt_or_occupied_slot_cancels_restart_evidence() {
        for (empty, prompt) in [(false, false), (true, true)] {
            let mut s = Speed::load(PathBuf::new());
            s.phase = Phase::Used;
            s.spot = Some((114, 546));
            let t = Instant::now();
            for ms in [0, 500, 1000] {
                s.observe_start(t + Duration::from_millis(ms), true, false);
            }
            s.observe_start(t + Duration::from_millis(1500), empty, prompt);
            s.observe_start(t + Duration::from_millis(1600), true, false);
            if prompt {
                for ms in [1800, 2000, 3200] {
                    s.observe_start(t + Duration::from_millis(ms), true, false);
                }
            }
            assert!(s.phase == Phase::Used && !s.retried_start);
        }
    }

    #[test]
    fn lost_tool_requires_confirmed_absence_and_a_started_round() {
        let mut s = Speed::load(PathBuf::new());
        s.phase = Phase::Punching;
        for _ in 0..3 {
            assert!(!s.observe_tool(false));
        }
        assert!(s.observe_tool(true));
        s.round.sent = 20;
        for _ in 0..3 {
            assert!(!s.observe_tool(false));
            assert!(s.phase == Phase::Punching);
        }
        assert!(!s.observe_tool(false));
        assert!(s.phase == Phase::Inspect);
        assert_eq!((s.rounds, s.last, s.round.sent), (1, 20, 0));
        s.phase = Phase::Combat;
        for _ in 0..4 {
            assert!(!s.observe_tool(false));
        }
        assert!(!s.running());
    }
    #[test]
    #[ignore = "local glove screenshot"]
    fn glove_scales() {
        let bytes = fs::read("target/glove.raw").unwrap();
        let pixels = bytes.as_chunks::<4>().0;
        let mut f = Frame(vec![0; 800 * 599]);
        for (i, b) in pixels.iter().enumerate() {
            f.0[(252 + i / 303) * 800 + 305 + i % 303] = u32::from_le_bytes(*b);
        }
        assert!(glove(&f));
        assert!(tool(&f, 400));
        for (left, top) in [
            (8, 48),
            (710, 55),
            (20, 420),
            (711, 420),
            (164, 75),
            (555, 354),
        ] {
            let mut f = Frame(vec![0; 800 * 599]);
            for j in 0..80 {
                for i in 0..80 {
                    f.0[(top + j) * 800 + left + i] =
                        u32::from_le_bytes(pixels[(74 + j) * 303 + 142 + i]);
                }
            }
            assert!(glove(&f), "glove at {left},{top}");
        }
        for size in [40, 60, 80, 120, 160, 240] {
            for shift in 0..3 {
                let mut f = Frame(vec![0; 800 * 599]);
                for j in 0..size {
                    for i in 0..size {
                        f.0[(200 + j + shift) * 800 + 250 + i] = u32::from_le_bytes(
                            pixels[(74 + j * 80 / size) * 303 + (142 + i * 80 / size)],
                        );
                    }
                }
                assert!(glove(&f), "size {size} shift {shift}");
            }
        }
    }

    #[test]
    #[ignore = "local empty slot capture"]
    fn before_purchase() {
        let bytes = fs::read("target/speedgame.raw").unwrap();
        let f = Frame(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| u32::from_le_bytes(*b))
                .collect(),
        );
        println!(
            "view {:?} warning {} tool {}",
            f.read(),
            prompt(&f, true),
            tool(&f, 400)
        );
        assert!(f.hotbar_view().slots[1].empty);
    }
}

#[test]
#[ignore = "Local screenshot benchmarks, no inputs"]
fn benchmark_search_speed() {
    use std::hint::black_box;
    let bytes = fs::read("target/speedgame.raw").unwrap();
    let mut f = Frame(
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect(),
    );
    assert_eq!(f.0.len(), 800 * 599);
    for (file, width, x, y, red) in [
        ("", 0, 0, 0, true),
        ("", 0, 0, 0, false),
        ("8368a8", 204, 298, 340, true),
        ("2eae78", 288, 265, 472, false),
        ("glove", 303, 305, 252, false),
    ] {
        if !file.is_empty() {
            let buf = fs::read(format!("target/{file}.raw")).unwrap();
            for (i, b) in buf.as_chunks::<4>().0.iter().enumerate() {
                f.0[(y + i / width) * 800 + x + i % width] = u32::from_le_bytes(*b);
            }
        }
        let mut times = [0; 5];
        for t in &mut times {
            let start = Instant::now();
            for _ in 0..60 {
                black_box(if file == "glove" {
                    glove(black_box(&f))
                } else {
                    prompt(black_box(&f), red)
                });
            }
            *t = start.elapsed().as_nanos() / 60;
        }
        times.sort_unstable();
        println!(
            "Striking Speed {file:?}, red={red} median {} ns/read",
            times[2]
        );
    }
}

#[test]
fn shifted_prompts_keep_every_original_alignment_and_reject_plain_regions() {
    for red in [true, false] {
        let pat = if red { NEAR } else { HIT };
        for (x, y) in [
            (130, 0),
            (520, 591),
            (337, 365),
            (395, 486),
            (429, 500),
            (430, 500),
            (301, 332),
            (386, 405),
        ] {
            let mut f = Frame(vec![0; 800 * 599]);
            for (j, bits) in pat.into_iter().enumerate() {
                for i in 0..64 {
                    if bits & (1 << i) != 0 {
                        f.0[(y + j) * 800 + x + i] = if red { 0xee3024 } else { 0xf0f0f0 };
                    }
                }
            }
            assert!(prompt(&f, red), "at {x},{y} red {red}");
        }
        for c in [0, 0xff3322, 0xffffff] {
            assert!(!prompt(&Frame(vec![c; 800 * 599]), red));
        }
    }
}

#[test]
fn resetting_the_speed_editor_restores_all_five_intervals() {
    let dir = std::env::temp_dir().join(format!("mighty-rust-speed-reset-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Speed::load(dir.clone());
    assert!(!s.custom_delays());
    assert!(s.save_delays([750, 1000, 900, 1050, 500]));
    assert!(s.custom_delays());
    s.reset_delays();
    assert_eq!(Speed::load(dir.clone()).delays, DEFAULT_DELAYS);
    std::fs::remove_file(dir.join("speed-delays.txt")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}
