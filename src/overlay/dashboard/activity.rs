use super::widgets::*;
use super::*;
use crate::stats::calendar;
use sidebar::rounded;

pub(super) unsafe fn summary(ui: &Overlay, dc: HDC, left: i32, end: i32) {
    let stats = &ui.stats;
    let (date, month, year) = calendar(stats.activity.today);
    text(dc, left, 75, "Dashboard", 21, TEXT);
    right(dc, end, 75, &format!("{month} {date}, {year}"), 13, MUTED);
    let span = (end - left - 16) / 3;
    for (i, (name, value, icon)) in [
        ("This session", clock(stats.session.modes.iter().sum()), 7),
        ("All time", clock(stats.total.modes.iter().sum()), 6),
        ("Food eaten", stats.total.food.to_string(), 11),
    ]
    .into_iter()
    .enumerate()
    {
        let x = left + i as i32 * (span + 8);
        let w = if i == 2 { end - x } else { span };
        panel(dc, [x, 96, w, 73], &[]);
        sidebar::draw_icon(dc, x + 12, 115, icon, CARD, ROSE);
        text(dc, x + 36, 115, name, 13, 0xc7c5c5);
        text(
            dc,
            x + 11,
            144,
            &value,
            if value.len() > 9 { 19 } else { 23 },
            TEXT,
        );
        if i == 2 {
            right(
                dc,
                x + w - 12,
                146,
                &format!("{} this run", stats.session.food),
                12,
                MUTED,
            );
        }
    }
}

const TOP: i32 = 246;
const STEP: i32 = 15;
const SCALE: [u32; 5] = [0x2b2929, 0x28214f, 0x342c91, 0x4842d9, ACCENT];

struct Grid {
    x: i32,
    first: u32,
    cols: i32,
}
impl Grid {
    fn new(left: i32, end: i32, today: u32) -> Self {
        let cols = (end - left - 32) / STEP;
        Self {
            x: end - cols * STEP + 2,
            first: today - today % 7 - (cols as u32 - 1) * 7,
            cols,
        }
    }
}
pub(super) fn hit(left: i32, end: i32, x: i32, y: i32, today: u32) -> Option<u32> {
    let g = Grid::new(left, end, today);
    let (dx, dy) = (x - g.x, y - TOP);
    if !(0..g.cols * STEP - 2).contains(&dx) || !(0..7 * STEP - 2).contains(&dy) {
        return None;
    }
    let day = g.first + (dx / STEP * 7 + dy / STEP) as u32;
    (day <= today).then_some(day)
}
fn shade(ms: u64) -> u32 {
    SCALE[match ms {
        0 => 0,
        1..=899_999 => 1,
        900_000..=3_599_999 => 2,
        3_600_000..=10_799_999 => 3,
        _ => 4,
    }]
}
pub(super) fn week_hit(left: i32, end: i32, x: i32, y: i32, today: u32) -> Option<u32> {
    if !(left..end).contains(&x) || !(263..350).contains(&y) {
        return None;
    }
    Some(today - 6 + ((x - left) * 7 / (end - left)) as u32)
}

unsafe fn week(ui: &Overlay, dc: HDC, left: i32, end: i32) {
    let h = &ui.stats.activity;
    let first = h.today - 6;
    let mut total = 0;
    for i in 0..7 {
        let day = first + i;
        let x = left + (end - left) * (2 * i as i32 + 1) / 14;
        let ms: u64 = h.days.get(&day).map_or(0, |m| m.iter().sum());
        total += ms;
        let today = day == h.today;
        let hot = ui.hot == Some(Action::Day(day));
        let color = if today {
            ACCENT
        } else if hot {
            TEXT
        } else {
            MUTED
        };
        let weekday = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][(day % 7) as usize];
        label(dc, x, 275, weekday, 12, color);
        let bg = if day < h.since { 0x201f1f } else { shade(ms) };
        if hot || today {
            rounded(
                dc,
                [x - 19, 289, 38, 38],
                8,
                BG,
                if hot { TEXT } else { ACCENT },
            );
        }
        let edge = if hot {
            TEXT
        } else if today {
            ACCENT
        } else {
            BG
        };
        rounded(dc, [x - 17, 291, 34, 34], 6, edge, bg);
        label(
            dc,
            x,
            307,
            &calendar(day).0.to_string(),
            15,
            if bg == ACCENT {
                0x101010
            } else if day < h.since {
                MUTED
            } else {
                TEXT
            },
        );
        let short = if day < h.since {
            "—".into()
        } else if ms == 0 {
            "0m".into()
        } else if ms < 60_000 {
            "<1m".into()
        } else if ms < 3_600_000 {
            format!("{}m", ms / 60_000)
        } else {
            format!("{}h {:02}m", ms / 3_600_000, ms / 60_000 % 60)
        };
        label(dc, x, 340, &short, 12, if ms > 0 { TEXT } else { MUTED });
    }
    text(dc, left, 240, "Last 7 days", 17, TEXT);
    right(dc, end, 240, &clock(total), 17, ACCENT);
}

pub(super) unsafe fn draw(ui: &Overlay, dc: HDC, left: i32, end: i32) {
    let history = &ui.stats.activity;
    let g = Grid::new(left, end, history.today);
    let focus = match ui.hot {
        Some(Action::Day(day)) => day,
        _ => history.today,
    };
    if !ui.expanded_activity {
        week(ui, dc, left, end);
    } else {
        for (row, name) in [(0, "Mon"), (2, "Wed"), (4, "Fri"), (6, "Sun")] {
            text(dc, left, TOP + row * STEP + 6, name, 12, MUTED);
        }
        for col in 0..g.cols {
            let x = g.x + col * STEP;
            let first = g.first + col as u32 * 7;
            let (day, month, _) = calendar(first);
            if (day <= 7 || (col == 0 && day <= 15)) && col < g.cols - 1 {
                text(dc, x, 230, month, 12, MUTED);
            }
            for row in 0..7 {
                let date = first + row as u32;
                if date > history.today {
                    break;
                }
                let y = TOP + row * STEP;
                let ms = history.days.get(&date).map_or(0, |m| m.iter().sum());
                let color = if date < history.since {
                    0x222121
                } else {
                    shade(ms)
                };
                let outline = if ui.hot == Some(Action::Day(date)) {
                    TEXT
                } else if date == history.today {
                    ACCENT
                } else {
                    color
                };
                fill(dc, x, y, 13, 13, outline);
                if outline != color {
                    fill(dc, x + 1, y + 1, 11, 11, color);
                }
            }
        }
    }
    let first = if ui.expanded_activity {
        g.first
    } else {
        history.today - 6
    };
    let active = history
        .days
        .range(first..=history.today)
        .filter(|(_, times)| times.iter().any(|&ms| ms > 0))
        .count();
    let days = if active == 1 { "day" } else { "days" };
    let summary = if ui.expanded_activity {
        format!("{active} active {days} · {} weeks", g.cols)
    } else {
        format!("{active} active {days}")
    };
    text(dc, left, 369, &summary, 12, MUTED);
    right(dc, end - 227, 369, "Less", 12, MUTED);
    for (i, c) in SCALE.into_iter().enumerate() {
        rounded(dc, [end - 219 + i as i32 * 13, 364, 11, 11], 3, BG, c);
    }
    right(dc, end - 118, 369, "More", 12, MUTED);
    action_button(
        dc,
        ui,
        [end - 98, 356, 98, 27],
        Action::ExpandActivity,
        if ui.expanded_activity {
            "Show week"
        } else {
            "Show more"
        },
        false,
    );
    panel(dc, [left, 391, end - left, 55], &[]);
    let (d, m, y) = calendar(focus);
    let title = if focus == history.today {
        format!("Today · {m} {d}")
    } else {
        format!("{m} {d}, {y}")
    };
    text(dc, left + 12, 407, &title, 14, TEXT);
    let times = history.days.get(&focus).copied().unwrap_or_default();
    let total = times.iter().sum::<u64>();
    let note = if focus < history.since {
        "Before tracking began"
    } else if total == 0 {
        "No farming recorded"
    } else {
        MENU[(0..7).max_by_key(|&i| times[i]).unwrap()]
    };
    text(dc, left + 12, 429, note, 13, MUTED);
    if focus >= history.since {
        right(
            dc,
            end - 12,
            417,
            &clock(total),
            21,
            if total > 0 { ACCENT } else { MUTED },
        );
    }
}

#[test]
fn grid_matches_monday_and_sunday_and_excludes_future_days() {
    for end in [646, 684] {
        for weekday in 0..7 {
            let today = 140000 + weekday;
            let grid = Grid::new(220, end, today);
            assert_eq!(grid.first % 7, 0);
            assert_eq!(hit(220, end, grid.x, TOP, today), Some(grid.first));
            assert_eq!(
                hit(220, end, end - 5, TOP + weekday as i32 * STEP, today),
                Some(today)
            );
            assert_eq!(
                hit(220, end, end - 5, TOP + (weekday + 1) as i32 * STEP, today),
                None
            );
        }
    }
}

#[test]
fn week_includes_today_and_previous_six_days() {
    for (left, end) in [(220, 646), (182, 684)] {
        for i in 0..7 {
            let x = left + (end - left) * (2 * i + 1) / 14;
            assert_eq!(week_hit(left, end, x, 307, 140001), Some(139995 + i as u32));
        }
        assert_eq!(week_hit(left, end, end - 1, 340, 140001), Some(140001));
        assert_eq!(week_hit(left, end, end - 1, 369, 140001), None);
    }
}
