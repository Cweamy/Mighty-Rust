//! Mode-specific setup above the common Auto Eat controls and action area.
use super::widgets::*;
use super::*;
use sidebar::rounded;

pub(super) fn food_hit(ui: &Overlay, end: i32, x: i32, y: i32) -> Option<Action> {
    let mut action = None;
    for (high, cy) in [(false, 299), (true, 336)] {
        food_row(ui, end, cy, high, |a, center, w, act, style| {
            if (a..a + w).contains(&x)
                && (center - style.height() / 2..center + style.height() / 2).contains(&y)
            {
                action = Some(act);
            }
        });
    }
    action
}
unsafe fn food(ui: &Overlay, dc: HDC, l: i32, r: i32, i: usize) {
    let on = ui.eat.config.enabled[i];
    panel(dc, [l, 240, r - l, 116], &[38]);
    paint_control(
        dc,
        ui,
        [l, 259, r - l],
        Action::Auto(i),
        Style::Switch("Auto Eat", on),
    );
    let protected = match i {
        0 => ui.strike.features()[1],
        2 | 3 => ui.lift.options(i).protein,
        _ => false,
    };
    let slots = crate::eat::food_start(i, protected) + 1;
    let base = if ui.hot == Some(Action::Auto(i)) {
        HOVER
    } else {
        CARD
    };
    rounded(dc, [l + 85, 248, 80, 22], 5, base, 0x2d2a29);
    label(dc, l + 125, 259, &format!("Slots {slots}–0"), 12, 0xcecccc);
    if i == crate::solo::MODE && on {
        paint_control(
            dc,
            ui,
            [r - 150, 258, 88],
            Action::TestFood,
            Style::Button("Test food"),
        );
    }
    for (high, cy) in [(false, 299), (true, 336)] {
        food_labels(dc, l, cy, high);
        food_row(ui, r, cy, high, |x, y, w, a, style| {
            paint_control(dc, ui, [x, y, w], a, style)
        });
    }
}

unsafe fn shop_row(ui: &Overlay, dc: HDC, l: i32, r: i32, shop: Shop) {
    let spot = ui.shop_spot(shop);
    panel(dc, [l, 100, r - l, 44], &[]);
    let color = if spot.is_some() { ROSE } else { MUTED };
    let (x, y) = (l + 21, 122);
    rounded(dc, [x - 6, y - 6, 12, 12], 6, CARD, color);
    rounded(dc, [x - 4, y - 4, 8, 8], 4, color, CARD);
    fill(dc, x - 1, y - 9, 2, 5, color);
    fill(dc, x - 1, y + 4, 2, 5, color);
    fill(dc, x - 9, y - 1, 5, 2, color);
    fill(dc, x + 4, y - 1, 5, 2, color);
    text(dc, l + 40, 122, "Buy spot", 14, TEXT);
    let coords = spot.map_or_else(|| "Not set".into(), |(a, b)| format!("{a}, {b}"));
    text(dc, l + 113, 122, &coords, 14, color);
    if spot.is_some() {
        paint_control(
            dc,
            ui,
            [r - 252, 122, 52],
            Action::ClearSpot(shop),
            Style::Button("Clear"),
        );
        paint_control(
            dc,
            ui,
            [r - 194, 122, 82],
            Action::PreviewSpot(shop),
            Style::Button("Preview"),
        );
    }
    paint_control(
        dc,
        ui,
        [r - 106, 122, 100],
        Action::PickSpot(shop),
        Style::Button(if spot.is_some() {
            "Change spot"
        } else {
            "Set buy spot"
        }),
    );
}

unsafe fn speed(ui: &Overlay, dc: HDC, l: i32, r: i32) {
    striking::draw_limit(ui, dc, r, 1);
    shop_row(ui, dc, l, r, Shop::Speed);
    text(dc, l + 2, 162, "Punch delays", 15, TEXT);
    if ui.speed.custom_delays() {
        paint_control(
            dc,
            ui,
            [r - 73, 162, 73],
            Action::ResetDelays,
            Style::Button("Reset"),
        );
    } else {
        right(dc, r - 2, 162, "Milliseconds", 12, MUTED);
    }
    for j in 0..5 {
        let a = l + (r - l) * j / 5 + 2;
        let b = l + (r - l) * (j + 1) / 5 - 2;
        let k = j as usize;
        let edit = ui.speed.edit.as_ref().filter(|(idx, _)| *idx == k);
        let hot = ui.hot == Some(Action::SpeedDelay(k));
        let tint = if edit.is_some() {
            EMPH
        } else if hot {
            HOVER
        } else {
            CARD
        };
        let edge = if edit.is_some() {
            ACCENT
        } else if hot {
            0x5e5958
        } else {
            LINE
        };
        rounded(dc, [a, 178, b - a, 52], 6, BG, edge);
        rounded(dc, [a + 1, 179, b - a - 2, 50], 5, edge, tint);
        label(
            dc,
            (a + b) / 2,
            191,
            ["1 → 2", "2 → 3", "3 → 4", "4 → M2", "M2 → M1"][k],
            12,
            if hot || edit.is_some() { ROSE } else { MUTED },
        );
        let value = match edit {
            Some((_, d)) if !d.is_empty() => format!("{d}|"),
            Some(_) => format!("{}|", ui.speed.delays[k]),
            None => format!("{} ms", ui.speed.delays[k]),
        };
        centered_label(dc, (a + b) / 2, 212, b - a - 4, &value, 15, TEXT);
    }
}

unsafe fn station(ui: &Overlay, dc: HDC, l: i32, r: i32, i: usize) {
    let stats = &ui.stats;
    let session = ("This session", clock(stats.session.modes[i]));
    let total = ("All time", clock(stats.total.modes[i]));
    if matches!(i, 5 | 6) {
        let level = ui.treadmill.preference(i);
        let pacing = ui.treadmill.pacing(i);
        panel(dc, [r - 228, 63, 228, 32], &[]);
        for (a, b, mode, name) in treadmill_stats(r) {
            segment_button(
                dc,
                [a, 79, b - a],
                name,
                i == mode,
                ui.hot == Some(Action::TreadmillStat(mode)),
            );
        }
        if ui.treadmill.has_timing(i) {
            let timing = ui
                .treadmill
                .saved_timing(i)
                .unwrap_or_else(|| "Saved timing".into());
            right(
                dc,
                r - 302,
                79,
                &timing,
                12,
                if pacing == Pacing::Optimal {
                    ROSE
                } else {
                    MUTED
                },
            );
            paint_control(
                dc,
                ui,
                [r - 293, 79, 57],
                Action::Treadmill(i, TreadmillChange::Reset),
                Style::Button("Reset"),
            );
        }
        panel(dc, [l, 103, r - l, 34], &[]);
        for (x, b, n, name) in treadmill_choices(l, r) {
            segment_button(
                dc,
                [x, 120, b - x],
                name,
                level == n,
                ui.hot == Some(Action::Treadmill(i, TreadmillChange::Level(n))),
            );
        }
        panel(dc, [l, 144, r - l, 32], &[]);
        for (x, b, p) in treadmill_modes(l, r) {
            segment_button(
                dc,
                [x, 160, b - x],
                p.label(),
                pacing == p,
                ui.hot == Some(Action::Treadmill(i, TreadmillChange::Pacing(p))),
            );
        }
        let [drain, regen] = ui.treadmill.rate_labels(i);
        metrics(
            dc,
            [l, 184, r - l, 49],
            &[session, total, ("Drain", drain), ("Regen", regen)],
            None,
        );
    } else {
        let opts = ui.lift.options(i);
        panel(dc, [l, 102, r - l - 136, 36], &[]);
        panel(dc, [r - 126, 102, 126, 36], &[]);
        for (x, b, action, name) in lift_choices(i, l, r) {
            match action {
                Action::LiftLevel(_, n) => segment_button(
                    dc,
                    [x, 120, b - x],
                    name,
                    opts.level == n,
                    ui.hot == Some(action),
                ),
                Action::Protein(_) => paint_control(
                    dc,
                    ui,
                    [x, 120, b - x],
                    action,
                    Style::Switch("Protein", opts.protein),
                ),
                _ => unreachable!(),
            }
        }
        metrics(dc, [l, 149, r - l, 79], &[session, total], None);
    }
    text(dc, l + 10, 120, "Level", 13, MUTED);
}

fn hint(ui: &Overlay, i: usize) -> (String, bool) {
    use Action::*;
    let tip = match ui.hot {
        Some(TreadmillStat(_)) => {
            Some("Each stat keeps its own level, pacing and Auto Eat setting.")
        }
        Some(PickSpot(_)) => Some("Click the tool’s purchase pad in Roblox to save its position."),
        Some(PreviewSpot(_)) => Some("Check the saved pad position before starting."),
        Some(ClearSpot(_)) => Some("Forget the saved buy spot for this mode."),
        Some(Protein(_)) => Some("Put Protein in slot 1. Up to 3 attempts when inactive."),
        Some(TestFood) => Some("Run one Auto Eat test without starting durability training."),
        Some(SpeedDelay(_)) => Some("Type the delay in milliseconds. Tab moves to the next field."),
        Some(ResetDelays) => Some("Restore all five punch delays to their defaults."),
        Some(Auto(_)) => Some("Auto Eat pauses training for food and stops if none is left."),
        Some(Threshold(..) | FoodTrack(..) | Reset(_) | Number(_)) => {
            Some("Eating percentages are shared across all modes.")
        }
        Some(SpeedGoal(_)) => Some("Training stops at the selected fatigue limit."),
        Some(LiftLevel(_, 0) | Treadmill(_, TreadmillChange::Level(0))) => {
            Some("Choose the highest unlocked level each round.")
        }
        Some(Treadmill(_, TreadmillChange::Pacing(p))) => Some(pace_hint(p)),
        Some(Treadmill(_, TreadmillChange::Reset)) => {
            Some("Clear the learned timing for this treadmill mode.")
        }
        _ => None,
    };
    if let Some(tip) = tip {
        return (tip.into(), false);
    }
    if let Some(result) = ui.lift.result(i).or_else(|| ui.treadmill.result(i)) {
        return (result, true);
    }
    if i == 1 && !ui.speed.message.is_empty() {
        return (ui.speed.result(), true);
    }
    if i == crate::solo::MODE && !ui.solo.message.is_empty() {
        return (ui.solo.message.clone(), true);
    }
    let s = match i {
        1 if ui.speed.spot.is_none() => "Set the buy spot for the Striking Speed tool.",
        1 => "Equip your style in slot 1. The training tool uses slot 2.",
        4 if ui.solo.spot.is_none() => "Set the buy spot for the Solo Durability tool.",
        4 => "Waits for full HP between rounds. Combat response is off.",
        2 | 3 if ui.lift.options(i).protein => "Put Protein in slot 1. Press any key to stop.",
        5 | 6 => pace_hint(ui.treadmill.pacing(i)),
        _ => "Stand at the station. Press any key to stop.",
    };
    (s.into(), false)
}
fn pace_hint(p: Pacing) -> &'static str {
    match p {
        Pacing::Optimal => "Learns when to start from stamina drain and recovery.",
        Pacing::FullStart => "Waits for full stamina before each round.",
        Pacing::NoStamCheck => "Answers every prompt without waiting for stamina.",
    }
}

pub(super) unsafe fn draw(ui: &Overlay, dc: HDC, l: i32, r: i32, i: usize) {
    if i == 0 {
        striking::draw(ui, dc, l, r);
        if ui.strike.panel == crate::strike::Panel::Training {
            food(ui, dc, l, r, i);
            striking::training_footer(ui, dc, l, r);
        }
        return;
    }
    text(
        dc,
        l,
        79,
        if i >= 5 { "Treadmill" } else { MODES[i] },
        21,
        TEXT,
    );
    match i {
        1 => speed(ui, dc, l, r),
        4 => {
            right(dc, r, 79, "Tool in slot 1", 13, MUTED);
            shop_row(ui, dc, l, r, Shop::Solo);
            let [hp, loss, limit, rounds] = ui.solo.metrics();
            metrics(
                dc,
                [l, 155, r - l, 75],
                &[
                    ("HP", hp),
                    ("Loss per tick", loss),
                    ("Stop near", limit),
                    ("Rounds", rounds),
                ],
                Some(2),
            );
        }
        _ => station(ui, dc, l, r, i),
    }
    food(ui, dc, l, r, i);
    let action = match i {
        1 => Action::UseShop(Shop::Speed),
        4 => Action::UseShop(Shop::Solo),
        5 | 6 => Action::UseTreadmill(i),
        _ => Action::UseLift(i),
    };
    action_button(dc, ui, [l, 369, r - l, 38], action, "Start Auto", true);
    let (s, alert) = hint(ui, i);
    footer(dc, ui, l, r, &s, alert);
}
