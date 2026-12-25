use super::notifications::snapshot::read_frame;
use std::{
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::HWND;

// Missing frames break a pair. Stop as soon as two consecutive reads agree.
fn settled_reading(startup: bool, frames: impl Iterator<Item = Option<u32>>) -> Option<u32> {
    let mut last = None;
    let attempts = if startup { 24 } else { 4 };
    for next in frames.take(attempts) {
        if next.is_some() && next == last {
            return next;
        }
        last = next;
    }
    None
}

#[derive(Default)]
pub(crate) struct Live {
    pub value: Option<u32>,
    pub start: Option<u32>,
    pub completed: u32,
    pending: Option<Instant>,
    job: Option<JoinHandle<Option<u32>>>,
}
impl Live {
    pub fn begin(&mut self) {
        *self = Self::default();
        self.pending = Some(Instant::now());
    }
    pub fn after_unit(&mut self) {
        self.completed += 1;
        self.recheck();
    }
    pub fn recheck(&mut self) {
        self.pending = Some(Instant::now() + Duration::from_millis(160));
    }
    pub fn waiting(&self) -> bool {
        self.pending.is_some()
    }
    pub fn reached(&self, limit_percent: u32) -> bool {
        self.value.is_some_and(|value| value >= limit_percent * 100)
    }
    pub fn display(&self) -> String {
        self.value
            .map_or_else(|| "—".into(), |v| format!("{:.2}%", v as f64 / 100.))
    }
    pub fn gain(&self) -> Option<f64> {
        let diff = self.value?.checked_sub(self.start?)?;
        if diff == 0 || self.completed == 0 {
            return None;
        }
        Some(diff as f64 / 100. / self.completed as f64)
    }
    pub fn poll(&mut self, game: HWND) -> Option<Result<(), &'static str>> {
        let at = self.pending?;
        if Instant::now() < at {
            return None;
        }
        if at.elapsed() > Duration::from_secs(4) {
            self.pending = None;
            return Some(Err("Fatigue check timed out"));
        }
        if let Some(job) = &self.job {
            if !job.is_finished() {
                return None;
            }
            let reading = self.job.take()?.join().ok().flatten();
            return Some(self.accept(reading));
        }
        let hwnd = game as usize;
        let startup = self.value.is_none();
        self.job = Some(thread::spawn(move || {
            // The overlay may still be collapsing over the HUD at startup.
            let frames = (0..).map_while(|attempt| {
                if attempt > 0 {
                    thread::sleep(Duration::from_millis(60));
                }
                if at.elapsed() >= Duration::from_secs(4) {
                    return None;
                }
                // An invitation overlaps the digits. Let the UI dismiss it;
                // never use those frames as fatigue samples.
                loop {
                    let Some(frame) = crate::eat::windows::capture(hwnd as HWND) else {
                        return Some(None);
                    };
                    if !super::invite::visible(&frame) {
                        return Some(read_frame(frame));
                    }
                    if at.elapsed() >= Duration::from_secs(3) {
                        return None;
                    }
                    thread::sleep(Duration::from_millis(60));
                }
            });
            settled_reading(startup, frames)
        }));
        None
    }
    pub(crate) fn accept(&mut self, v: Option<u32>) -> Result<(), &'static str> {
        self.pending = None;
        let Some(v) = v else {
            self.value = None;
            return Err("Fatigue unreadable. Check the HUD and retry.");
        };
        if self.value.is_some_and(|old| v < old || v - old > 500) {
            self.value = None;
            return Err("Unexpected fatigue change. Check the HUD.");
        }
        self.start.get_or_insert(v);
        self.value = Some(v);
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_waits_for_a_matching_pair_after_hidden_frames() {
        let frames = [
            None,
            None,
            None,
            None,
            Some(284),
            None,
            Some(285),
            Some(284),
            Some(284),
        ];
        assert_eq!(settled_reading(true, frames.into_iter()), Some(284));
        assert_eq!(settled_reading(false, frames.into_iter()), None);
        assert_eq!(settled_reading(true, std::iter::repeat(None)), None);
    }

    #[test]
    fn gain_requires_known_readings_positive_progress_and_completed_units() {
        for (start, value, completed, expected) in [
            (None, None, 0, None),
            (None, Some(250), 2, None),
            (Some(100), None, 2, None),
            (Some(100), Some(100), 2, None),
            (Some(100), Some(250), 0, None),
            (Some(100), Some(99), 2, None),
            (Some(100), Some(250), 2, Some(0.75)),
        ] {
            let live = Live {
                start,
                value,
                completed,
                ..Live::default()
            };
            assert_eq!(live.gain(), expected, "{start:?} -> {value:?}, {completed}");
        }
    }

    #[test]
    fn measures_from_first_frame_and_rejects_uncertain_progress() {
        let mut f = Live::default();
        f.accept(Some(1)).unwrap();
        f.completed = 7;
        f.accept(Some(7)).unwrap();
        assert_eq!(f.display(), "0.07%");
        assert_eq!(format!("{:.5}", f.gain().unwrap()), "0.00857");
        assert!(f.accept(Some(700)).is_err());
        assert!(f.accept(None).is_err());
        assert_eq!(f.display(), "—");
    }
}

// Stop at the first no-gain checkpoint (formerly the 1/3 warning).
pub(crate) const BAG_CHECK_SETS: u32 = 7;
#[derive(Default)]
pub struct BagCheck {
    baseline: Option<[u8; 42]>,
    sets: u32,
    sampled: bool,
    missed: u32,
    attempted: bool,
}
impl BagCheck {
    pub fn needs_frame(&self) -> bool {
        !self.sampled
    }

    pub fn observe(&mut self, frame: &crate::eat::vision::Frame) {
        self.attempted = true;
        if self.sampled {
            return;
        }
        if let Some(cols) = super::notifications::snapshot::signature(frame) {
            self.record(cols);
        }
    }
    fn record(&mut self, cols: [u8; 42]) {
        if self.baseline.is_none_or(|old| {
            old.iter()
                .zip(cols)
                .map(|(a, b)| (a ^ b).count_ones())
                .sum::<u32>()
                > 2
        }) {
            self.baseline = Some(cols);
            self.sets = 0;
        } else {
            self.sets += 1;
        }
        self.sampled = true;
        self.missed = 0;
    }
    pub fn stalled(&self) -> bool {
        self.sets >= BAG_CHECK_SETS
    }
    pub fn finished(&mut self) -> Result<(), &'static str> {
        if !self.sampled && self.attempted {
            self.missed += 1;
        }
        self.sampled = false;
        self.attempted = false;
        if self.missed >= 7 {
            return Err("Fatigue HUD hidden. Check your position.");
        }

        Ok(())
    }
}
#[test]
fn bag_check_resets_on_change_and_ignores_missing_frames() {
    let mut b = BagCheck::default();
    b.record([3; 42]);
    b.finished().unwrap();
    for _ in 0..6 {
        b.record([3; 42]);
        b.finished().unwrap();
    }
    assert!(!b.stalled());
    b.attempted = true;
    b.finished().unwrap();
    assert!(!b.stalled());
    b.record([7; 42]);
    b.finished().unwrap();
    for n in 1..=7 {
        b.record([7; 42]);
        assert_eq!(b.stalled(), n == 7);
        b.finished().unwrap();
    }
}
#[test]
#[ignore = "read-only live Roblox fatigue check at 800x599"]
fn live_fatigue_startup() {
    unsafe {
        crate::SetThreadDpiAwarenessContext(crate::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let game = crate::find_player();
    assert!(!game.is_null());
    let mut live = Live::default();
    live.begin();
    loop {
        if let Some(result) = live.poll(game) {
            result.unwrap();
            println!("Stable fatigue {}", live.display());
            break;
        }
        thread::sleep(Duration::from_millis(15));
    }
}
