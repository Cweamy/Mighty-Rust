//! Optional consumables. No duration model, purchase path or hunger-based confirmation.
use super::{
    digit,
    vision::Frame,
    windows::{self, MealCursor, Pending},
};
use crate::HWND;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Protein,
    Scalar,
}
use Kind::*;

// Client coordinates below the narrow purple track. A failed match is
// not evidence of expiry. Require readable, quiet background in empty cells.
fn status(f: &Frame, kind: Kind) -> Option<bool> {
    let dark = |(r, g, b): (i32, i32, i32)| r.max(g).max(b) < 53;
    for y in [141, 149] {
        if (12..117).filter(|&x| dark(f.rgb(x, y))).count() < 98 {
            return None;
        }
    }
    for y in 144..147 {
        if (12..117)
            .filter(|&x| {
                let (r, g, b) = f.rgb(x, y);
                (b > 120 && b > r + 25 && r > g + 35)
                    || ((45..=84).contains(&r) && (r - g).abs() + (g - b).abs() < 10)
            })
            .count()
            < 100
        {
            return None;
        }
    }
    let gold = |(r, g, b): (i32, i32, i32)| r > 115 && g > b + 25 && r > b + 45;
    let red = |(r, g, b): (i32, i32, i32)| {
        (43..170).contains(&r) && 2 * r > 3 * g.max(b) && (g - b).abs() < 25
    };
    let mut clear = true;
    for c in (15..=105).step_by(18) {
        let count = |x: i32, y: i32, w: i32, h: i32, test: fn((i32, i32, i32)) -> bool| {
            (y..y + h)
                .map(|j| (x..x + w).filter(|&i| test(f.rgb(c + i, 152 + j))).count())
                .sum::<usize>()
        };
        let amber = count(-8, 0, 16, 14, gold);
        let crimson = count(-8, 0, 16, 14, red);
        let shade = count(-8, 0, 16, 14, dark);
        let caps = |test: fn((i32, i32, i32)) -> bool| {
            count(-5, 1, 10, 3, test) >= 10 && count(-5, 10, 10, 3, test) >= 9
        };
        let icon = if (48..=115).contains(&amber)
            && caps(gold)
            && count(-8, 4, 5, 6, gold) >= 12
            && count(3, 4, 5, 6, gold) >= 12
            && count(-3, 4, 6, 6, dark) >= 10
        {
            Protein
        } else if amber < 5
            && (30..=100).contains(&crimson)
            && caps(red)
            && count(-5, 0, 10, 1, dark) >= 6
            && count(-5, 13, 10, 1, dark) >= 6
            && count(-8, 4, 5, 6, dark) >= 10
            && count(3, 4, 5, 6, red) >= 6
            && (5..=24).contains(&count(-3, 4, 6, 6, red))
            && count(-3, 4, 6, 6, dark) >= 10
        {
            Scalar
        } else {
            clear &= amber < 4
                && crimson < 4
                && shade < 8
                && (152..166).all(|y| {
                    let (r, g, b) = f.rgb(c, y);
                    (c - 8..c + 8).all(|x| {
                        let (a, d, e) = f.rgb(x, y);
                        (a - r).abs().max((d - g).abs()).max((e - b).abs()) < 65
                    })
                });
            continue;
        };
        if icon == kind {
            return Some(true);
        }
    }
    clear.then_some(false)
}

pub(crate) fn safe(f: &Frame) -> bool {
    crate::combat::detect(f).is_some_and(|r| !r.red)
        && crate::combat::stamina_pixels(f).is_some()
        && Frame::meter_from(|x, y| f.rgb(x, y)).is_some()
        && crate::lift::vision::clear_for_food(f)
}

impl Kind {
    pub(crate) fn preview(self, f: &Frame) -> String {
        let state = match status(f, self) {
            Some(true) => "active",
            Some(false) => "absent",
            None => "unreadable",
        };
        format!(
            " | {self:?} slot {} reserved · {state} · preview only",
            self.slot() + 1
        )
    }
    fn slot(self) -> usize {
        usize::from(self == Scalar)
    }
}

// Timing guards for inputs only. The badge carries no dose or duration.
const SAMPLE: Duration = Duration::from_millis(90);
const RESPONSE: Duration = Duration::from_millis(900);
const SPACING: Duration = Duration::from_millis(1000);
const LIMIT: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sample {
    active: Option<bool>,
    occupied: bool,
    selected: Option<usize>,
}
impl Sample {
    fn read(f: &Frame, k: Kind) -> Result<Self, &'static str> {
        if !safe(f) {
            return Err("Unsafe HUD. Check combat or station");
        }
        let v = f.hotbar_view();
        if v.inventory
            || (v.slots.is_empty() && f.possible_hotbar())
            || v.slots.iter().filter(|s| s.selected).count() > 1
            || v.slots
                .iter()
                .enumerate()
                .any(|(i, s)| s.center.0 >= 0 && f.slot_key(s.center.0) != Some(i))
        {
            return Err("Check hotbar and close inventory");
        }
        let occupied = |i: usize| v.slots.get(i).is_some_and(|s| s.center.0 >= 0 && !s.empty);
        if k == Scalar && !occupied(0) {
            return Err("Put your style in slot 1");
        }
        Ok(Self {
            active: status(f, k),
            occupied: occupied(k.slot()),
            selected: v.equipped(),
        })
    }
}

#[derive(Debug, PartialEq)]
enum Action {
    Wait,
    Key(usize),
    Drink,
    Ready,
}
#[derive(Default, Clone, Copy, PartialEq)]
enum Step {
    #[default]
    Check,
    Equip,
    Confirm,
    Restore,
    Done,
}

#[derive(Default)]
pub(crate) struct Batch {
    // Release a held input before returning the cursor on stop.
    input: Option<Pending>,
    cursor: Option<MealCursor>,
    step: Step,
    previous: Option<Sample>,
    next: Option<Instant>,
    since: Option<Instant>,
    attempts: u8,
    // No more probes after a missing highlight, depletion or failed confirmation.
    skipped: bool,
    pub(crate) note: &'static str,
}

impl Batch {
    pub(crate) fn boundary(&mut self) {
        if self.skipped {
            self.note = "";
        } else if self.done() {
            self.step = Step::Check;
            self.attempts = 0;
            self.next = None;
        }
    }
    pub(crate) fn busy(&self) -> bool {
        !self.done() && (self.next.is_some() || self.input.is_some())
    }
    pub(crate) fn done(&self) -> bool {
        self.step == Step::Done
    }
    fn change(&mut self, step: Step, action: Action) -> Action {
        self.step = step;
        self.previous = None;
        self.since = None;
        action
    }
    fn finish(&mut self, k: Kind, s: Sample, note: &'static str) -> Action {
        self.note = note;
        // Slot 1 must be highlighted for SP and clear before lifting.
        if (s.selected == Some(0)) != (k == Scalar) {
            self.change(Step::Restore, Action::Key(0))
        } else {
            self.change(Step::Done, Action::Ready)
        }
    }
    fn decide(&mut self, k: Kind, mut s: Sample, timeout: bool) -> Result<Action, &'static str> {
        if self.done() {
            return Ok(Action::Ready);
        }
        if self.step == Step::Restore {
            s.active = None;
            s.occupied = false;
        }
        // A transient equip flash is not a reason to drink or retry.
        if timeout && self.step == Step::Equip && s.selected != Some(k.slot()) {
            self.skipped = true;
            if k == Scalar
                && s.selected == Some(0)
                && self.previous.is_none_or(|p| p.selected != s.selected)
            {
                // The style just reappeared. Verify it without toggling it off.
                self.note = "No equip highlight";
                return Ok(self.change(Step::Restore, Action::Wait));
            }
            return Ok(self.finish(k, s, "No equip highlight"));
        }
        let old = self.previous.replace(s);
        if old != Some(s) {
            if !timeout {
                return Ok(Action::Wait);
            }
            if old.is_none_or(|p| p.selected != s.selected) || self.step == Step::Restore {
                return Err("Cannot verify equipped key");
            }
        }
        if self.step == Step::Restore {
            if (k == Scalar && s.selected == Some(0)) || (k == Protein && s.selected.is_none()) {
                return Ok(self.change(Step::Done, Action::Ready));
            }
            return if timeout {
                Err("Check equipped key before training")
            } else {
                Ok(Action::Wait)
            };
        }
        if self.attempts == 0 && s.active == Some(true) {
            return Ok(self.finish(k, s, "Buff active"));
        }
        if !s.occupied || timeout {
            self.skipped = true;
            let note = if !s.occupied {
                "Slot empty"
            } else if self.step == Step::Equip {
                "No equip highlight"
            } else {
                "Not confirmed"
            };
            return Ok(self.finish(k, s, note));
        }
        if self.step == Step::Check && s.active.is_none() {
            return Ok(self.finish(k, s, "Status unclear. Skipped"));
        }
        // The initial press needs absence. Follow-ups require the positive
        // color, fresh selection and their own interval after button-up.
        if s.active != Some(self.attempts > 0) {
            return Ok(Action::Wait);
        }
        if self.attempts >= LIMIT {
            return Ok(self.finish(k, s, "Buff active"));
        }
        if s.selected != Some(k.slot()) {
            if self.step == Step::Equip {
                return Ok(Action::Wait);
            }
            return Ok(self.change(Step::Equip, Action::Key(k.slot())));
        }
        self.attempts += 1;
        Ok(self.change(Step::Confirm, Action::Drink))
    }
    pub(crate) fn tick(&mut self, game: HWND, k: Kind) -> Result<bool, &'static str> {
        if self.done() {
            return Ok(true);
        }
        if let Some(pending) = &mut self.input {
            match pending.poll(game) {
                None => return Ok(false),
                Some(false) => return Err("Supplement input interrupted"),
                Some(true) => {
                    self.input = None;
                    self.cursor = None;
                    self.next = Some(
                        Instant::now()
                            + if self.step == Step::Confirm {
                                SPACING
                            } else {
                                SAMPLE
                            },
                    );
                }
            }
            return Ok(false);
        }
        let now = Instant::now();
        if self.next.is_some_and(|at| now < at) {
            return Ok(false);
        }
        if self
            .next
            .is_some_and(|at| now.duration_since(at) > SAMPLE * 3)
        {
            self.previous = None;
        }
        self.next = Some(now + SAMPLE);
        let timeout = now.duration_since(*self.since.get_or_insert(now)) >= RESPONSE;
        let f = windows::capture(game).ok_or("Cannot capture 800 × 599 HUD")?;
        let sample = Sample::read(&f, k)?;
        if now.elapsed() > SAMPLE || !windows::ready(game) {
            return Err("Check Roblox focus or slow HUD");
        }
        self.input = match self.decide(k, sample, timeout)? {
            Action::Ready => return Ok(true),
            Action::Wait => return Ok(false),
            Action::Key(i) => Pending::key(game, digit(i)),
            Action::Drink => MealCursor::click(game, &mut self.cursor),
        };
        self.input.as_ref().ok_or("Supplement input blocked")?;
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pair(b: &mut Batch, k: Kind, s: Sample) -> Action {
        assert_eq!(b.decide(k, s, false), Ok(Action::Wait));
        b.decide(k, s, false).unwrap()
    }
    fn slot(k: Kind, active: bool) -> Sample {
        Sample {
            active: Some(active),
            occupied: true,
            selected: Some(k.slot()),
        }
    }

    #[test]
    fn highlighted_slot_uses_at_most_three_then_waits_for_expiry() {
        for k in [Protein, Scalar] {
            let mut b = Batch::default();
            let mut s = slot(k, false);
            for _ in 0..3 {
                assert_eq!(pair(&mut b, k, s), Action::Drink);
                s.active = Some(true);
            }
            assert_eq!(pair(&mut b, k, s), Action::Key(0));
            s.selected = (k == Scalar).then_some(0);
            assert_eq!(b.decide(k, s, false), Ok(Action::Wait));
            s.active = None;
            assert_eq!(b.decide(k, s, false), Ok(Action::Ready));
            b.boundary();
            s.active = Some(true);
            assert_eq!(pair(&mut b, k, s), Action::Ready);
            b.boundary();
            s.active = Some(false);
            assert_eq!(b.decide(k, s, false), Ok(Action::Wait));
            s.active = Some(true);
            assert_eq!(pair(&mut b, k, s), Action::Ready);
            b.boundary();
            s.active = Some(false);
            assert_eq!(pair(&mut b, k, s), Action::Key(k.slot()));
        }
    }

    #[test]
    fn no_highlight_resumes_training_without_another_probe() {
        for k in [Protein, Scalar] {
            let mut b = Batch::default();
            let mut s = slot(k, false);
            s.selected = None;
            assert_eq!(pair(&mut b, k, s), Action::Key(k.slot()));
            assert_eq!(pair(&mut b, k, s), Action::Wait);
            let action = b.decide(k, s, true).unwrap();
            if k == Scalar {
                assert_eq!(action, Action::Key(0));
                s.selected = Some(0);
                assert_eq!(pair(&mut b, k, s), Action::Ready);
            } else {
                assert_eq!(action, Action::Ready);
            }
            assert_eq!(b.attempts, 0);
            b.boundary();
            assert!(b.done());
            assert_eq!(b.decide(k, s, false), Ok(Action::Ready));
        }
    }

    #[test]
    fn lost_highlight_at_equip_timeout_skips_without_another_probe() {
        for k in [Protein, Scalar] {
            let mut b = Batch::default();
            let mut s = slot(k, false);
            s.selected = None;
            assert_eq!(pair(&mut b, k, s), Action::Key(k.slot()));
            assert_eq!(b.decide(k, slot(k, false), false), Ok(Action::Wait));
            let action = b.decide(k, s, true).unwrap();
            if k == Scalar {
                assert_eq!(action, Action::Key(0));
                assert!(!b.done());
                s.selected = Some(0);
                assert_eq!(pair(&mut b, k, s), Action::Ready);
            } else {
                assert_eq!(action, Action::Ready);
            }
            b.boundary();
            assert_eq!(b.attempts, 0);
            assert!(b.done());
        }
    }

    #[test]
    fn newly_returned_style_needs_confirmation_without_another_keypress() {
        let mut b = Batch::default();
        let mut s = slot(Scalar, false);
        s.selected = Some(0);
        assert_eq!(pair(&mut b, Scalar, s), Action::Key(1));
        assert_eq!(
            b.decide(Scalar, slot(Scalar, false), false),
            Ok(Action::Wait)
        );
        assert_eq!(b.decide(Scalar, s, true), Ok(Action::Wait));
        assert!(!b.done());
        assert_eq!(pair(&mut b, Scalar, s), Action::Ready);
        assert_eq!(b.attempts, 0);
    }

    #[test]
    fn empty_or_unconfirmed_slot_never_loops() {
        for k in [Protein, Scalar] {
            for empty in [false, true] {
                let mut b = Batch::default();
                let mut s = slot(k, false);
                if !empty {
                    assert_eq!(pair(&mut b, k, s), Action::Drink);
                }
                s.occupied = !empty;
                s.selected = (k == Scalar).then_some(0);
                if empty {
                    assert_eq!(pair(&mut b, k, s), Action::Ready);
                } else {
                    assert_eq!(pair(&mut b, k, s), Action::Wait);
                    assert_eq!(b.decide(k, s, true), Ok(Action::Ready));
                }
                b.boundary();
                s.occupied = true;
                assert!(b.done());
                assert_eq!(b.decide(k, s, false), Ok(Action::Ready));
            }
        }
    }

    #[test]
    fn scalar_requires_key_two_and_must_restore_key_one() {
        let mut b = Batch::default();
        let mut s = slot(Scalar, false);
        s.selected = Some(0);
        assert_eq!(pair(&mut b, Scalar, s), Action::Key(1));
        s.selected = Some(1);
        assert_eq!(pair(&mut b, Scalar, s), Action::Drink);
        s.occupied = false;
        s.selected = None;
        assert_eq!(pair(&mut b, Scalar, s), Action::Key(0));
        assert_eq!(pair(&mut b, Scalar, s), Action::Wait);
        assert!(b.decide(Scalar, s, true).is_err());
    }
    fn hud(icons: &[Kind]) -> Frame {
        let mut f = Frame(vec![0x8895a0; 800 * 599]);
        for y in [141, 149] {
            f.0[y * 800 + 10..y * 800 + 118].fill(0);
        }
        for y in 144..147 {
            f.0[y * 800 + 10..y * 800 + 118].fill(0x404040);
            f.0[y * 800 + 10..y * 800 + 27].fill(0x9900cc);
        }
        for (i, kind) in icons.iter().enumerate() {
            let c = 15 + 18 * i;
            for y in 0..14 {
                let row = (152 + y) * 800 + c;
                let half = if y == 0 || y == 13 {
                    4
                } else if !(3..11).contains(&y) {
                    5
                } else {
                    7
                };
                f.0[row - half..=row + half].fill(0x191919);
                if y == 0 || y == 13 {
                    continue;
                }
                let paint = if *kind == Protein { 0xd59925 } else { 0x933434 };
                if matches!(y, 1 | 2 | 11 | 12) {
                    f.0[row - 4..=row + 4].fill(paint);
                } else {
                    f.0[row + 4..=row + 6].fill(paint);
                    if *kind == Protein {
                        f.0[row - 6..=row - 4].fill(paint);
                    } else {
                        f.0[row..row + 2].fill(paint);
                    }
                }
            }
        }
        f
    }

    #[test]
    fn icon_order_and_visibility_are_independent() {
        for icons in [
            vec![],
            vec![Protein],
            vec![Scalar],
            vec![Protein, Scalar],
            vec![Scalar, Protein],
        ] {
            let f = hud(&icons);
            for kind in [Protein, Scalar] {
                assert_eq!(status(&f, kind), Some(icons.contains(&kind)));
            }
        }
        let mut f = hud(&[]);
        for y in 152..166 {
            f.0[y * 800 + 8..y * 800 + 23].fill(0xaa2323);
        }
        assert_eq!(status(&f, Scalar), None);
        f.0.fill(0);
        assert_eq!(status(&f, Protein), None);
    }
}
