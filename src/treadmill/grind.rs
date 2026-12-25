use super::{MAX_LEVEL, ONE_RUN_MS};
use std::{fs, path::Path};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pacing {
    #[default]
    Optimal,
    FullStart,
    NoStamCheck,
}
impl Pacing {
    pub fn label(self) -> &'static str {
        match self {
            Self::Optimal => "Optimal Grind",
            Self::FullStart => "Full Start",
            Self::NoStamCheck => "No Stam Check",
        }
    }
    pub fn checks(self) -> bool {
        self != Self::NoStamCheck
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Settings {
    pub level: u8,
    pub pacing: Pacing,
    pub waits: [u8; MAX_LEVEL as usize],
    // Bit n means waiting itself drained stamina on level n + 1.
    pub drains_idle: u8,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            level: 0,
            pacing: Pacing::Optimal,
            waits: [0; 5],
            drains_idle: 0,
        }
    }
}
impl Settings {
    pub fn load(dir: &Path) -> [Self; 2] {
        let data = fs::read_to_string(dir.join("treadmill.txt")).unwrap_or_default();
        let mut lines = data.lines();
        std::array::from_fn(|_| {
            let mut fields = lines.next().unwrap_or_default().split_whitespace();
            let level = fields
                .next()
                .and_then(|n| n.parse().ok())
                .filter(|n| *n <= MAX_LEVEL)
                .unwrap_or_default();
            // Preserve the two original toggle settings and their learned waits.
            let pacing = match fields.next() {
                Some("0") => Pacing::FullStart,
                Some("2") => Pacing::NoStamCheck,
                _ => Pacing::Optimal,
            };
            let waits = std::array::from_fn(|_| {
                fields
                    .next()
                    .and_then(|n| n.parse().ok())
                    .filter(|n| *n <= 30)
                    .unwrap_or_default()
            });
            Self {
                level,
                pacing,
                waits,
                drains_idle: fields
                    .next()
                    .and_then(|s| s.parse::<u8>().ok())
                    .unwrap_or(0)
                    & 31,
            }
        })
    }
    pub fn save(dir: &Path, settings: [Self; 2]) -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let rows = settings.map(|s| {
            let pacing = match s.pacing {
                Pacing::FullStart => "0",
                Pacing::Optimal => "1",
                Pacing::NoStamCheck => "2",
            };
            let mut fields = vec![s.level.to_string(), pacing.to_string()];
            fields.extend(s.waits.map(|n| n.to_string()));
            fields.push(s.drains_idle.to_string());
            fields.join(" ")
        });
        fs::write(dir.join("treadmill.txt"), rows.join("\n"))
    }
    pub fn wait(self, level: Option<u8>) -> u8 {
        if self.pacing == Pacing::Optimal
            && let Some(n @ 1..=MAX_LEVEL) = level
            && self.drains_idle & (1 << (n - 1)) == 0
        {
            self.waits[usize::from(n - 1)]
        } else {
            0
        }
    }
    pub fn has_timing(self) -> bool {
        if self.level == 0 {
            self.drains_idle != 0 || self.waits.iter().any(|v| *v > 0)
        } else {
            self.drains_idle & (1 << (self.level - 1)) != 0
                || self.waits[usize::from(self.level - 1)] > 0
        }
    }
    pub fn clear_timing(&mut self) {
        if self.level == 0 {
            self.waits.fill(0);
            self.drains_idle = 0;
        } else {
            self.waits[usize::from(self.level - 1)] = 0;
            self.drains_idle &= !(1 << (self.level - 1));
        }
    }
}

// Keep the planned delay separate from the live deadline. The player may
// still be recovering, or the bar may fall even before the first key.
#[derive(Default, Debug)]
pub(super) struct Grind {
    pub wait_seconds: u8,
    pub remaining: u8,
    pub deadline_ms: u64,
    first_press: Option<u64>,
    seen_stamina: bool,
    low_since: Option<u64>,
    pub measured: bool,
}
impl Grind {
    pub fn start(&mut self, wait: u8) {
        *self = Self {
            wait_seconds: wait,
            remaining: wait,
            deadline_ms: u64::from(wait) * 1000,
            ..Self::default()
        };
    }
    pub fn waiting(&mut self, elapsed: u64) -> bool {
        self.remaining = self.deadline_ms.saturating_sub(elapsed).div_ceil(1000) as u8;
        self.remaining > 0
    }
    pub fn adjust_recovery(&mut self, elapsed: u64, px: u8, regen: u16) {
        if elapsed >= self.deadline_ms || self.first_press.is_some() {
            return;
        }
        // Solve stamina + regen*t >= drain*(remaining - t), with a cap
        // at 100% stamina. Only use regen measured during this opening.
        let min_wait = u64::from(self.wait_seconds) * 1000;
        let drain = 100_000. / (ONE_RUN_MS - min_wait) as f64;
        let stamina = 100. * f64::from(px) / f64::from(super::rates::FULL);
        let deficit = drain * (ONE_RUN_MS - elapsed) as f64 / 1000. - stamina;
        let more_ms = (1000. * deficit / (drain + f64::from(regen) / 100.))
            .max(0.)
            .ceil() as u64;
        self.deadline_ms = (elapsed + more_ms).clamp(min_wait, 30_000);
    }
    pub fn pressed(&mut self, now: u64) {
        self.first_press.get_or_insert(now);
    }
    // Require two blue-bar samples at or below 2%, after observing a charged
    // bar. A covered HUD or a single noisy frame cannot teach a new delay.
    pub fn observe(&mut self, now: u64, px: Option<u8>) -> Option<u8> {
        if self.measured {
            return None;
        }
        let Some(px) = px else {
            self.low_since = None;
            return None;
        };
        if px >= 116 {
            self.seen_stamina = true;
        }
        let start = self.first_press?;
        if !self.seen_stamina || px > 5 {
            self.low_since = None;
            return None;
        }
        let first = *self.low_since.get_or_insert(now);
        if now - first < 45 {
            return None;
        }
        if now - first > 400 {
            self.low_since = Some(now);
            return None;
        }
        self.measured = true;
        let active = first.saturating_sub(start);
        if active <= 30_000 || active >= ONE_RUN_MS {
            return None;
        }
        // Round to the nearest second so sub-frame timing differences around
        // the end of an otherwise successful run don't add another second.
        let wait = ((ONE_RUN_MS - active + 500) / 1000) as u8;
        // A full minute may reach the low pixel threshold with about a
        // second to spare. Let the rate estimate correct even a stale 1s wait.
        (wait > 0).then_some(wait)
    }
}

#[derive(Debug)]
pub(super) struct StationSpots {
    seed: u64,
    previous: u32,
    focus_right: bool,
}
impl Default for StationSpots {
    fn default() -> Self {
        use std::time::{SystemTime, UNIX_EPOCH};
        Self {
            seed: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as u64,
            previous: 60,
            focus_right: false,
        }
    }
}
impl StationSpots {
    pub fn focus_ranges(x: i32) -> [(i32, i32); 2] {
        [(x - 44, x - 31), (x + 31, x + 44)]
    }
    // Use the wings of the 120 px stat button. Stay away from its center
    // label and rounded ends. A retry always crosses to the other wing.
    pub fn focus(&mut self, (x, y): (i32, i32)) -> (i32, i32) {
        self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        self.focus_right = !self.focus_right;
        let (start, end) = Self::focus_ranges(x)[usize::from(self.focus_right)];
        let col = start + ((self.seed >> 32) % (end - start + 1) as u64) as i32;
        (col, y)
    }
    // Inside the circled machine face, clear of both the stat and level rows.
    // Move across the face between attempts even on a slightly off-center seat.
    pub fn next(&mut self) -> (i32, i32) {
        self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        self.previous = (self.previous + 30 + ((self.seed >> 32) as u32 % 66)) % 125;
        (340 + self.previous as i32, 216)
    }
}
