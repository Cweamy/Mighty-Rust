//! Stamina slopes use the same validated five HUD rows as the rest of the
//! macro. Internally, rates are hundredths of a percentage point per second.
use crate::combat::STAMINA_AREA;
use std::collections::VecDeque;

pub(super) const FULL: u32 = STAMINA_AREA.w as u32;
pub(super) fn percent(px: u8) -> u8 {
    (u32::from(px) * 100 / FULL) as u8
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Readings {
    pub percent: Option<u8>,
    pub drain: Option<u16>,
    pub regen: Option<u16>,
}
impl Readings {
    pub fn refill_seconds(self, px: u8) -> Option<u32> {
        let rate = u32::from(self.regen?);
        Some(((FULL - u32::from(px)) * 10_000).div_ceil(FULL * rate))
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Activity {
    #[default]
    Recovery,
    Waiting,
    Running,
}

// Fit the slope against actual timestamps. Fixed frame deltas would make
// estimates change when desktop duplication drops a frame or the PC is busy.
#[derive(Default, Debug)]
struct Trend {
    origin: u64,
    end: u64,
    n: f64,
    x: f64,
    y: f64,
    xx: f64,
    yy: f64,
    xy: f64,
}
impl Trend {
    fn add(&mut self, ms: u64, px: u8) {
        if self.n == 0.0 {
            self.origin = ms;
        }
        self.end = ms;
        let x = (ms - self.origin) as f64 / 1000.;
        let y = f64::from(px);
        self.n += 1.;
        self.x += x;
        self.y += y;
        self.xy += x * y;
        self.xx += x * x;
        self.yy += y * y;
    }
    fn slope(&self, min_ms: u64, confidence: f64) -> Option<f64> {
        if self.n < 5. || self.end - self.origin < min_ms {
            return None;
        }
        let cov = self.n * self.xy - self.x * self.y;
        let time = self.n * self.xx - self.x * self.x;
        let level = self.n * self.yy - self.y * self.y;
        if time <= 0. || level <= 0. || cov * cov < confidence * time * level {
            return None;
        }
        let px_per_sec = cov / time;
        if px_per_sec.abs() * ((self.end - self.origin) as f64) < 3500. {
            return None;
        }
        Some(px_per_sec * 100. / f64::from(FULL))
    }
}

#[derive(Debug, Default)]
pub(super) struct Tracker {
    pub values: Readings,
    activity: Activity,
    recent: VecDeque<(u64, u8)>,
    run: Trend,
    exhausted: bool,
}
impl Tracker {
    pub fn start_round(&mut self) {
        self.recent.clear();
        self.run = Trend::default();
        self.exhausted = false;
        self.values.drain = None;
    }
    // The long estimate is only used for learning. Avoid the flat trace
    // after depletion and any recovery at the end of the round.
    pub fn capacity_ms(&self) -> Option<u64> {
        let slope = self.run.slope(8_000, 0.94)?;
        (slope < 0.).then(|| (-100_000. / slope).round() as u64)
    }
    pub fn observe(&mut self, phase: Activity, now: u64, px: Option<u8>) -> Option<i32> {
        self.values.percent = px.map(percent);
        let px = px?;
        if self.activity != phase
            || self
                .recent
                .back()
                .is_some_and(|&(t, _)| now.saturating_sub(t) > 1200)
        {
            self.recent.clear();
            self.activity = phase;
            if !self.exhausted {
                self.run = Trend::default();
            }
        }
        if self
            .recent
            .back()
            .is_some_and(|&(t, _)| now.saturating_sub(t) < 55)
        {
            return None;
        }
        while self.recent.front().is_some_and(|&(t, _)| now - t > 4_000) {
            self.recent.pop_front();
        }
        self.recent.push_back((now, px));
        if phase == Activity::Running && !self.exhausted && px > 5 {
            self.run.add(now, px);
        }
        let mut trend = Trend::default();
        for &(t, v) in &self.recent {
            trend.add(t, v);
        }
        let per_sec = trend.slope(1_200, 0.8)?;
        let rate = (per_sec * 100.).round() as i32;
        if rate == 0 || rate.abs() > 10_000 {
            return None;
        }
        if rate > 0 {
            self.values.regen = Some(rate as u16);
        } else if phase == Activity::Running {
            self.values.drain = Some((-rate) as u16);
        }
        Some(rate)
    }
    pub fn freeze_drain(&mut self) {
        self.exhausted = true;
    }
}
