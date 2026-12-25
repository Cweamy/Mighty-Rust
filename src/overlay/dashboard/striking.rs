use super::widgets::*;
use super::*;
use crate::strike::{
    Control::{self, *},
    DEFAULT, DEFAULT_GAPS, Panel, Strike,
};
use sidebar::rounded;

fn tabs(left: i32, end: i32) -> [(Control, i32, i32, &'static str); 2] {
    let mid = (left + end) / 2;
    [
        (
            Control::Tab(Panel::Adjustment),
            left,
            mid - left,
            "Punch Speed Adjustment",
        ),
        (Control::Tab(Panel::Training), mid, end - mid, "Training"),
    ]
}

const LIMIT_WIDTH: i32 = 54;
const LIMIT_TOP: i32 = 65;
const LIMIT_HEIGHT: i32 = 28;

fn limits(mode: usize, end: i32) -> impl Iterator<Item = (i32, Action, &'static str)> {
    let choice = |high| {
        if mode == 0 {
            Action::Strike(HighTarget(high))
        } else {
            Action::SpeedGoal(high)
        }
    };
    [
        (end - LIMIT_WIDTH * 3, Action::Strike(DisableLimit), "Off"),
        (end - LIMIT_WIDTH * 2, choice(false), "65%"),
        (end - LIMIT_WIDTH, choice(true), "85%"),
    ]
    .into_iter()
    .skip(usize::from(mode != 0))
}
pub(super) fn limit_hit(mode: usize, end: i32, x: i32, y: i32) -> Option<Action> {
    if !(LIMIT_TOP..LIMIT_TOP + LIMIT_HEIGHT).contains(&y) {
        return None;
    }
    limits(mode, end)
        .find(|(l, _, _)| (*l..*l + LIMIT_WIDTH).contains(&x))
        .map(|(_, a, _)| a)
}
pub(super) unsafe fn draw_limit(ui: &Overlay, dc: HDC, end: i32, mode: usize) {
    let selected = if mode == 0 {
        Action::Strike(if ui.strike.tracking() {
            HighTarget(ui.strike.target() == 85)
        } else {
            DisableLimit
        })
    } else {
        Action::SpeedGoal(ui.speed.fatigue.high)
    };
    let width = LIMIT_WIDTH * if mode == 0 { 3 } else { 2 };
    right(dc, end - width - 10, 79, "Fatigue limit", 13, MUTED);
    panel(dc, [end - width, LIMIT_TOP, width, LIMIT_HEIGHT], &[]);
    for (x, action, title) in limits(mode, end) {
        segment_button(
            dc,
            [x, 79, LIMIT_WIDTH],
            title,
            selected == action,
            ui.hot == Some(action),
        );
    }
}

const TEST_WIDTH: i32 = 142;
pub(super) unsafe fn training_footer(ui: &Overlay, dc: HDC, l: i32, r: i32) {
    let s = &ui.strike;
    action_button(
        dc,
        ui,
        [l, 369, r - l - TEST_WIDTH - 8, 38],
        Action::Strike(Auto),
        "Start Auto",
        true,
    );
    action_button(
        dc,
        ui,
        [r - TEST_WIDTH, 369, TEST_WIDTH, 38],
        Action::Strike(FatigueTest),
        "7-set test",
        false,
    );
    let note = if ui.hot == Some(Action::Strike(FatigueTest)) {
        "Run seven sets to measure fatigue gain.".into()
    } else if !s.message.is_empty() {
        s.message.clone()
    } else if let Some(eta) = s.eta() {
        format!("Estimated time to {}%   ·   {eta}", s.target())
    } else if let Some(gain) = s.live.gain() {
        format!("Fatigue {}   ·   +{gain:.5}% per set", s.live.display())
    } else if s.tracking() && s.live.value.is_some() {
        format!("Fatigue {}", s.estimate())
    } else {
        "Start Auto uses your saved punch timings.".into()
    };
    footer(dc, ui, l, r, &note, false);
}

const ROWS: [i32; 3] = [162, 201, 240];
fn adjustment(row: usize, delta: i32) -> Control {
    match row {
        0 => Adjust(delta),
        _ => Gap(row - 1, delta),
    }
}
fn changed(s: &Strike, row: usize) -> bool {
    match row {
        0 => s.delay() != DEFAULT,
        _ => s.gaps()[row - 1] != DEFAULT_GAPS[row - 1],
    }
}
pub(super) fn hit(s: &Strike, left: i32, end: i32, x: i32, y: i32) -> Option<Control> {
    if !(left..end).contains(&x) {
        return None;
    }
    if s.confirm_m1 {
        let mid = (left + end) / 2;
        return ((296..336).contains(&y) && (x < mid - 4 || x >= mid + 4))
            .then_some(ConfirmM1(x < mid));
    }
    if (101..134).contains(&y) {
        return tabs(left, end)
            .into_iter()
            .find(|(_, a, w, _)| (*a..*a + *w).contains(&x))
            .map(|t| t.0);
    }
    if s.panel == Panel::Training {
        if (369..407).contains(&y) {
            if x >= end - TEST_WIDTH {
                return Some(FatigueTest);
            }
            if x < end - TEST_WIDTH - 8 {
                return Some(Auto);
            }
        }
        return None;
    }
    if (270..307).contains(&y) {
        return Some(Check);
    }
    if (379..417).contains(&y) {
        return Some(Auto);
    }
    if (336..372).contains(&y) {
        return Some(Feature(usize::from(x >= (left + end) / 2)));
    }
    for (i, cy) in ROWS.into_iter().enumerate() {
        if (cy - 14..cy + 14).contains(&y) {
            if (end - 40..end - 9).contains(&x) {
                return Some(adjustment(i, 25));
            }
            if (end - 157..end - 126).contains(&x) {
                return Some(adjustment(i, -25));
            }
            if (end - 121..end - 45).contains(&x) {
                return Some(Edit(i));
            }
            if changed(s, i) && (end - 224..end - 164).contains(&x) {
                return Some(adjustment(i, 0));
            }
        }
    }
    None
}
pub(super) unsafe fn draw(ui: &Overlay, dc: HDC, l: i32, r: i32) {
    let s = &ui.strike;
    let mid = (l + r) / 2;
    let hot = |a| ui.hot == Some(Action::Strike(a));
    text(dc, l, 79, "Striking Power", 21, TEXT);
    if s.confirm_m1 {
        panel(dc, [l, 120, r - l, 156], &[]);
        centered_label(
            dc,
            mid,
            150,
            r - l,
            "Did you see all 4 M1 punches?",
            20,
            TEXT,
        );
        centered_label(
            dc,
            mid,
            187,
            r - l,
            "Stamina drops overlapped or were hard to read.",
            14,
            MUTED,
        );
        centered_label(
            dc,
            mid,
            212,
            r - l,
            "Check the last burst only. Training is paused.",
            14,
            MUTED,
        );
        centered_label(
            dc,
            mid,
            249,
            r - l,
            &format!(
                "Burst {DEFAULT} ms   ·   M1 → M2 {} ms   ·   M2 → M1 {} ms",
                DEFAULT_GAPS[0], DEFAULT_GAPS[1]
            ),
            14,
            TEXT,
        );
        action_button(
            dc,
            ui,
            [l, 296, mid - l - 4, 40],
            Action::Strike(ConfirmM1(true)),
            "Yes, save defaults",
            true,
        );
        action_button(
            dc,
            ui,
            [mid + 4, 296, r - mid - 4, 40],
            Action::Strike(ConfirmM1(false)),
            "No, keep my timings",
            false,
        );
        return;
    }
    draw_limit(ui, dc, r, 0);
    panel(dc, [l, 101, r - l, 33], &[]);
    for (action, x, w, title) in tabs(l, r) {
        segment_button(
            dc,
            [x, 117, w],
            title,
            action == Control::Tab(s.panel),
            hot(action),
        );
    }
    if s.panel == Panel::Training {
        metrics(
            dc,
            [l, 147, r - l, 80],
            &[
                ("This session", clock(ui.stats.session.modes[0])),
                ("All time", clock(ui.stats.total.modes[0])),
                ("Sets", s.count().to_string()),
            ],
            Some(2),
        );
        return;
    }
    panel(dc, [l, 143, r - l, 117], &[39, 78]);
    for (i, cy) in ROWS.into_iter().enumerate() {
        text(
            dc,
            l + 12,
            cy,
            ["M1 burst duration", "M1 to M2", "M2 to next M1"][i],
            14,
            TEXT,
        );
        let ms = if i == 0 {
            s.delay() as u64
        } else {
            s.gaps()[i - 1]
        };
        if changed(s, i) {
            paint_control(
                dc,
                ui,
                [r - 224, cy, 60],
                Action::Strike(adjustment(i, 0)),
                Style::Button("Reset"),
            );
        }
        paint_control(
            dc,
            ui,
            [r - 157, cy, 31],
            Action::Strike(adjustment(i, -25)),
            Style::Button("−"),
        );
        paint_control(
            dc,
            ui,
            [r - 40, cy, 31],
            Action::Strike(adjustment(i, 25)),
            Style::Button("+"),
        );
        let edit = s.editing(i);
        let value = match edit {
            Some("") => format!("{ms}| ms"),
            Some(digits) => format!("{digits}| ms"),
            None => format!("{ms} ms"),
        };
        let edge = if edit.is_some() {
            ACCENT
        } else if hot(Edit(i)) {
            0x6d6a6a
        } else {
            0x42403f
        };
        rounded(dc, [r - 121, cy - 14, 76, 28], 5, CARD, edge);
        rounded(dc, [r - 120, cy - 13, 74, 26], 4, edge, BG);
        centered_label(
            dc,
            r - 83,
            cy,
            76,
            &value,
            14,
            if edit.is_some() { ROSE } else { TEXT },
        );
    }
    action_button(
        dc,
        ui,
        [l, 270, r - l, 37],
        Action::Strike(Check),
        "Auto Check",
        false,
    );
    centered_label(
        dc,
        mid,
        321,
        r - l,
        "Punch the air for calibration. Bags drain less stamina.",
        13,
        MUTED,
    );
    panel(dc, [l, 336, r - l, 36], &[]);
    fill(dc, mid, 342, 1, 24, LINE);
    for (i, (x, b)) in [(l, mid - 1), (mid + 1, r)].into_iter().enumerate() {
        paint_control(
            dc,
            ui,
            [x, 354, b - x],
            Action::Strike(Feature(i)),
            Style::Switch(["Rhythm", "Scalar"][i], s.features()[i]),
        );
    }
    action_button(
        dc,
        ui,
        [l, 379, r - l, 38],
        Action::Strike(Auto),
        "Start Auto",
        true,
    );
    let tip = match ui.hot {
        Some(Action::Strike(Feature(0))) => {
            Some("Auto Check waits for full Rhythm. Start Auto punches immediately.")
        }
        Some(Action::Strike(Feature(1))) => {
            Some("Auto only · Put style in slot 1 and Scalar in slot 2.")
        }
        Some(Action::Strike(Edit(_))) => Some("Type milliseconds. Tab moves to the next timing."),
        Some(Action::Strike(Check)) => Some("Equip your style and face away from the bag."),
        _ => None,
    };
    if let Some(hint) = tip {
        footer(dc, ui, l, r, hint, false);
    } else if !s.message.is_empty() {
        footer(dc, ui, l, r, &s.message, false);
    } else {
        fill(dc, l, 422, r - l, 1, LINE);
        text(
            dc,
            l,
            440,
            if s.features()[1] {
                "Style in slot 1 · Scalar in slot 2"
            } else {
                "Equip your fighting style first."
            },
            13,
            MUTED,
        );
        let progress = if !s.tracking() {
            "Continuous".into()
        } else if s.live.value.is_some() {
            format!("{} sets   ·   {}", s.count(), s.estimate())
        } else {
            format!("{} sets", s.count())
        };
        right(dc, r, 440, &progress, 13, TEXT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_timing_controls_match_normal_and_wide_layouts() {
        let mut s = Strike::load(std::env::temp_dir().join("mighty-rust-layout-test"));
        for (l, r) in [(220, 646), (182, 684)] {
            for x in l..r {
                let expected = if x < (l + r) / 2 {
                    Panel::Adjustment
                } else {
                    Panel::Training
                };
                assert_eq!(hit(&s, l, r, x, 116), Some(Control::Tab(expected)));
            }
            s.panel = Panel::Training;
            assert_eq!(hit(&s, l, r, r - 80, 396), Some(FatigueTest));
            assert_eq!(hit(&s, l, r, l + 80, 396), Some(Auto));
            assert_eq!(hit(&s, l, r, r - 15, 275), None);
            s.panel = Panel::Adjustment;
            for (i, cy) in ROWS.into_iter().enumerate() {
                assert_eq!(hit(&s, l, r, r - 76, cy), Some(Edit(i)));
                assert_eq!(hit(&s, l, r, r - 16, cy), Some(adjustment(i, 25)));
                assert_eq!(hit(&s, l, r, r - 136, cy), Some(adjustment(i, -25)));
            }
            assert_eq!(hit(&s, l, r, l + 30, 358), Some(Feature(0)));
            assert_eq!(hit(&s, l, r, r - 30, 358), Some(Feature(1)));
            for x in l..r {
                assert_eq!(hit(&s, l, r, x, 285), Some(Check));
            }
            assert_eq!(hit(&s, l, r, l + 50, 306), Some(Check));
            assert_eq!(hit(&s, l, r, l + 50, 323), None);
            assert_eq!(hit(&s, l, r, l + 50, 403), Some(Auto));
            s.confirm_m1 = true;
            assert_eq!(hit(&s, l, r, l + 50, 315), Some(ConfirmM1(true)));
            assert_eq!(hit(&s, l, r, r - 50, 315), Some(ConfirmM1(false)));
            assert_eq!(hit(&s, l, r, (l + r) / 2, 315), None);
            assert_eq!(hit(&s, l, r, l + 50, 403), None);
            s.confirm_m1 = false;
        }
    }
}
