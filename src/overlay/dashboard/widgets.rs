//! Shared visual controls for the dashboard, training and preferences.
use super::*;
use sidebar::rounded;

pub(super) const BG: u32 = 0x101010;
pub(super) const CARD: u32 = 0x1c1b1b;
pub(super) const HOVER: u32 = 0x282625;
pub(super) const BUTTON: u32 = 0x312f2e;
pub(super) const EMPH: u32 = 0x28213b;

#[derive(Clone, Copy)]
pub(super) enum Style {
    Button(&'static str),
    Switch(&'static str, bool),
    Check(&'static str, bool),
    Choice(&'static str, bool),
    Field,
    Track(bool),
}
impl Style {
    pub(super) fn height(self) -> i32 {
        match self {
            Self::Switch(..) => 35,
            Self::Check(..) => 34,
            _ => 28,
        }
    }
}

fn field(ui: &Overlay, action: Action) -> (String, bool) {
    match action {
        Action::Number(field) => ui.number.display(ui, field),
        Action::StopBind if ui.stop_binding => ("Press a key".into(), true),
        Action::StopBind => (ui.eat.config.stop_name(), false),
        Action::Bind if ui.eat.binding => ("Press a key".into(), true),
        Action::Bind => (ui.eat.config.key_name(), false),
        Action::MonitorInterval => match &ui.prefs.editing {
            Some(raw) => (format!("{raw}| min"), true),
            None => (format!("{} min", ui.prefs.minutes), false),
        },
        Action::ReplayBind if ui.replay.binding => ("Press shortcut".into(), true),
        Action::ReplayBind => (
            ui.replay
                .key
                .map(|s| s.label())
                .unwrap_or_else(|| "Not set".into()),
            false,
        ),
        _ => unreachable!(),
    }
}

pub(super) unsafe fn paint_control(
    dc: HDC,
    ui: &Overlay,
    rect: [i32; 3],
    action: Action,
    style: Style,
) {
    let [x, y, w] = rect;
    let hot = ui.hot == Some(action);
    let bg = if hot { HOVER } else { CARD };
    let ink = if hot { 0xffffff } else { TEXT };
    let pill = |s: &str, active: bool, base| {
        let color = if active {
            EMPH
        } else if hot {
            0x41403f
        } else {
            BUTTON
        };
        rounded(dc, [x, y - 14, w, 28], 5, base, color);
        if active {
            rounded(dc, [x + 6, y + 11, w - 12, 2], 1, color, ACCENT);
        }
        centered_label(
            dc,
            x + w / 2,
            y,
            w - 2,
            s,
            13,
            if active { 0x9694ff } else { ink },
        );
    };
    match style {
        Style::Button(s) => pill(
            s,
            false,
            if matches!(action, Action::CombatTest(_)) {
                BG
            } else {
                CARD
            },
        ),
        Style::Choice(s, on) => pill(s, on, CARD),
        Style::Track(high) => {
            let value = ui.food_percent(high);
            let accent = if high { ACCENT } else { 0xa79cfa };
            let start = x + 7;
            let width = w - 14;
            rounded(dc, [start, y - 2, width, 5], 2, CARD, 0x393736);
            let length = (value * width + 50) / 100;
            if length > 0 {
                rounded(
                    dc,
                    [start, y - 2, length, 5],
                    2.min(length / 2),
                    0x393736,
                    accent,
                );
            }
            let radius = if hot || ui.pressed == Some(action) {
                7
            } else {
                6
            };
            let center = start + length;
            rounded(
                dc,
                [center - radius, y - radius, 2 * radius, 2 * radius],
                radius,
                CARD,
                accent,
            );
            rounded(dc, [center - 3, y - 3, 6, 6], 3, accent, TEXT);
        }
        Style::Field => {
            let (s, active) = field(ui, action);
            let edge = if active {
                ACCENT
            } else if hot {
                0x666464
            } else {
                0x42403f
            };
            rounded(dc, [x, y - 14, w, 28], 5, CARD, edge);
            rounded(dc, [x + 1, y - 13, w - 2, 26], 4, edge, BG);
            centered_label(
                dc,
                x + w / 2,
                y,
                w - 8,
                &s,
                14,
                if active { ACCENT } else { ink },
            );
        }
        Style::Switch(s, on) => {
            if hot {
                rounded(dc, [x + 2, y - 17, w - 4, 34], 5, CARD, bg);
            }
            text(dc, x + 12, y, s, 14, ink);
            let sx = x + w - 46;
            let track = if on { ACCENT } else { 0x514e4e };
            rounded(dc, [sx, y - 9, 34, 18], 9, bg, track);
            rounded(
                dc,
                [sx + if on { 18 } else { 2 }, y - 7, 14, 14],
                7,
                track,
                0xffffff,
            );
        }
        Style::Check(s, on) => {
            if hot {
                rounded(dc, [x + 2, y - 17, w - 4, 34], 5, CARD, bg);
            }
            rounded(
                dc,
                [x + 12, y - 8, 16, 16],
                4,
                bg,
                if on { ACCENT } else { 0x686565 },
            );
            if on {
                label(dc, x + 20, y, "✓", 14, BG);
            } else {
                rounded(dc, [x + 13, y - 7, 14, 14], 3, 0x686565, bg);
            }
            text(
                dc,
                x + 38,
                y,
                s,
                14,
                if on || hot { TEXT } else { 0xc4c4c4 },
            );
        }
    }
}

pub(super) const ROSE: u32 = 0x9694ff;
pub(super) unsafe fn panel(dc: HDC, bounds: [i32; 4], rows: &[i32]) {
    let [x, y, w, h] = bounds;
    rounded(dc, [x, y, w, h], 7, BG, CARD);
    for row in rows {
        fill(dc, x + 12, y + row, w - 24, 1, LINE);
    }
}

pub(super) unsafe fn segment_button(dc: HDC, rect: [i32; 3], s: &str, active: bool, hot: bool) {
    let [x, y, w] = rect;
    if active || hot {
        rounded(
            dc,
            [x + 2, y - 13, w - 4, 26],
            5,
            CARD,
            if active { EMPH } else { HOVER },
        );
    }
    centered_label(
        dc,
        x + w / 2,
        y,
        w - 4,
        s,
        14,
        if active {
            ROSE
        } else if hot {
            TEXT
        } else {
            0xc4c4c4
        },
    );
}

pub(super) unsafe fn action_button(
    dc: HDC,
    ui: &Overlay,
    rect: [i32; 4],
    a: Action,
    name: &str,
    primary: bool,
) {
    let [x, y, w, h] = rect;
    let hot = ui.hot == Some(a);
    let pushed = hot && ui.pressed == Some(a);
    let bg = match (primary, hot, pushed) {
        (true, _, true) => 0x4c4adb,
        (true, true, _) => 0x827fff,
        (true, _, _) => ACCENT,
        (false, _, true) => 0x252322,
        (false, true, _) => 0x41403f,
        _ => BUTTON,
    };
    rounded(dc, [x, y, w, h], 7, BG, bg);
    let ink = if primary { 0x111010 } else { TEXT };
    let cy = y + h / 2 + i32::from(pushed);
    let left = if primary && name == "Start Auto" && w >= 190 {
        let sx = x + w / 2 - 50;
        for i in 0..10 {
            let d = (10 - i) / 2;
            fill(dc, sx + i, cy - d, 1, 2 * d + 1, ink);
        }
        8
    } else {
        0
    };
    centered_label(
        dc,
        x + w / 2 + left,
        cy,
        w - 8,
        name,
        if primary { 16 } else { 14 },
        ink,
    );
}

pub(super) fn food_row(
    ui: &Overlay,
    end: i32,
    cy: i32,
    high: bool,
    mut put: impl FnMut(i32, i32, i32, Action, Style),
) {
    let (track, width) = numbers::food_track(end);
    put(
        track - 7,
        cy,
        width + 14,
        Action::FoodTrack(high, end),
        Style::Track(high),
    );
    let cfg = ui.eat.config;
    let def = crate::eat::Config::default();
    if if high {
        cfg.high != def.high
    } else {
        cfg.low != def.low
    } {
        put(
            end - 237,
            cy,
            82,
            Action::Reset(high),
            Style::Button(if cfg.resets_both(high) {
                "Reset both"
            } else {
                "Reset"
            }),
        );
    }
    put(
        end - 148,
        cy,
        31,
        Action::Threshold(high, -1),
        Style::Button("−"),
    );
    put(
        end - 112,
        cy,
        64,
        Action::Number(numbers::Number::Hunger(high)),
        Style::Field,
    );
    put(
        end - 43,
        cy,
        31,
        Action::Threshold(high, 1),
        Style::Button("+"),
    );
}

pub(super) unsafe fn food_labels(dc: HDC, x: i32, y: i32, high: bool) {
    text(
        dc,
        x + 12,
        y,
        if high { "Eat to" } else { "Eat at" },
        14,
        TEXT,
    );
}

pub(super) unsafe fn metrics(
    dc: HDC,
    rect: [i32; 4],
    values: &[(&str, String)],
    accent: Option<usize>,
) {
    let [x, y, w, h] = rect;
    panel(dc, rect, &[]);
    let step = |i: usize| x + w * i as i32 / values.len() as i32;
    for (i, (name, value)) in values.iter().enumerate() {
        let a = step(i);
        if i > 0 {
            fill(dc, a, y + 11, 1, h - 22, LINE);
        }
        text(dc, a + 13, y + h / 2 - 11, name, 13, MUTED);
        let width = step(i + 1) - a - 24;
        let size = if width >= 160 {
            23
        } else if value.chars().count() >= 10 {
            14
        } else if h > 54 {
            18
        } else {
            16
        };
        text(
            dc,
            a + 12,
            y + h / 2 + 10,
            value,
            size,
            if Some(i) == accent && value != "—" {
                ROSE
            } else {
                TEXT
            },
        );
    }
}

pub(super) unsafe fn footer(dc: HDC, ui: &Overlay, x: i32, r: i32, s: &str, alert: bool) {
    let edit = ui.number.hint();
    fill(dc, x, 422, r - x, 1, LINE);
    centered_label(
        dc,
        (x + r) / 2,
        440,
        r - x,
        edit.unwrap_or(s),
        13,
        if !ui.number.error.is_empty() || alert && edit.is_none() {
            ROSE
        } else {
            MUTED
        },
    );
}
