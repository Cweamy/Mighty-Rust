use super::notifications::snapshot::read_frame;
use std::{
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::HWND;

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
        self.job = Some(thread::spawn(move || {
            let mut last = None;
            for _ in 0..4 {
                let next = crate::eat::windows::capture(hwnd as HWND).and_then(read_frame);
                if next.is_some() && next == last {
                    return next;
                }
                last = next;
                thread::sleep(Duration::from_millis(60));
            }
            None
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
        self.sets >= 17
    }
    pub fn warning(&self) -> Option<u32> {
        match self.sets {
            7..=11 => Some(1),
            12.. => Some(2),
            _ => None,
        }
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
    for _ in 0..13 {
        b.record([3; 42]);
        b.finished().unwrap();
    }
    assert_eq!(b.warning(), Some(2));
    b.record([7; 42]);
    assert_eq!(b.warning(), None);
    for _ in 0..16 {
        b.record([7; 42]);
        b.finished().unwrap();
    }
    b.record([7; 42]);
    assert!(b.stalled());
}
