use super::*;

const PANEL: u32 = 0x191716;
const ACTIVE: u32 = 0x23203b;
const HOVER: u32 = 0x292625;

// Both treadmill stats share one destination. Keep the settings row pinned.
const ITEMS: [(Action, i32, &str); 8] = [
    (Action::Page(None), 78, "Dashboard"),
    (Action::Page(Some(0)), 145, MENU[0]),
    (Action::Page(Some(1)), 185, MENU[1]),
    (Action::Page(Some(2)), 225, MENU[2]),
    (Action::Page(Some(3)), 265, MENU[3]),
    (Action::Page(Some(4)), 305, MENU[4]),
    (Action::TreadmillPage, 345, "Treadmill"),
    (Action::Config, 424, "Macro settings"),
];

pub(super) fn hit(y: i32) -> Option<Action> {
    ITEMS
        .iter()
        .find(|(_, cy, _)| (cy - 17..cy + 18).contains(&y))
        .map(|v| v.0)
}

// 16px line drawings. Each polyline has round caps and joins.
type Path = &'static [(u8, u8)];
const ICONS: [&[Path]; 12] = [
    &[
        &[(2, 2), (6, 2), (6, 6), (2, 6), (2, 2)],
        &[(10, 2), (14, 2), (14, 6), (10, 6), (10, 2)],
        &[(2, 10), (6, 10), (6, 14), (2, 14), (2, 10)],
        &[(10, 10), (14, 10), (14, 14), (10, 14), (10, 10)],
    ],
    &[&[(9, 1), (2, 9), (7, 9), (6, 15), (14, 6), (9, 6), (9, 1)]],
    &[&[(2, 4), (6, 8), (2, 12)], &[(8, 4), (12, 8), (8, 12)]],
    &[
        &[(1, 8), (15, 8)],
        &[(2, 6), (2, 10)],
        &[(4, 4), (4, 12)],
        &[(12, 4), (12, 12)],
        &[(14, 6), (14, 10)],
    ],
    &[
        &[(2, 2), (2, 14)],
        &[(14, 2), (14, 14)],
        &[(1, 14), (4, 14)],
        &[(12, 14), (15, 14)],
        &[(2, 6), (14, 6)],
        &[(5, 4), (5, 8)],
        &[(11, 4), (11, 8)],
    ],
    &[
        &[
            (8, 1),
            (14, 4),
            (13, 10),
            (11, 13),
            (8, 15),
            (5, 13),
            (3, 10),
            (2, 4),
            (8, 1),
        ],
        &[(5, 8), (7, 10), (11, 6)],
    ],
    &[&[(1, 8), (4, 8), (6, 2), (9, 14), (11, 8), (15, 8)]],
    &[
        &[(2, 12), (1, 9), (2, 6), (4, 4), (8, 3), (11, 4)],
        &[(14, 7), (15, 10), (14, 12)],
        &[(7, 11), (14, 4)],
    ],
    &[
        &[(2, 5), (8, 5)],
        &[(12, 5), (14, 5)],
        &[(8, 3), (12, 3), (12, 7), (8, 7), (8, 3)],
        &[(2, 11), (4, 11)],
        &[(8, 11), (14, 11)],
        &[(4, 9), (8, 9), (8, 13), (4, 13), (4, 9)],
    ],
    &[
        &[(2, 2), (5, 3), (12, 10), (10, 12), (3, 5), (2, 2)],
        &[(14, 2), (11, 3), (9, 5)],
        &[(6, 9), (4, 11)],
        &[(9, 13), (13, 9)],
        &[(3, 9), (7, 13)],
        &[(2, 14), (5, 11)],
        &[(11, 11), (14, 14)],
    ],
    &[
        &[
            (2, 12),
            (4, 9),
            (4, 6),
            (5, 4),
            (8, 3),
            (11, 4),
            (12, 6),
            (12, 9),
            (14, 12),
            (2, 12),
        ],
        &[(8, 2), (8, 3)],
        &[(7, 14), (9, 14)],
    ],
    &[
        &[(2, 2), (2, 6), (4, 8), (6, 6), (6, 2)],
        &[(4, 2), (4, 14)],
        &[(13, 14), (13, 2), (11, 3), (10, 8), (13, 8)],
    ],
];

fn masks() -> &'static [[u8; 256]; 12] {
    static CACHE: std::sync::OnceLock<[[u8; 256]; 12]> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                let x = (j % 16) as f32 + 0.5;
                let y = (j / 16) as f32 + 0.5;
                let mut d = 4.0f32;
                for path in ICONS[i] {
                    for pair in path.windows(2) {
                        let (ax, ay) = (pair[0].0 as f32, pair[0].1 as f32);
                        let (dx, dy) = (pair[1].0 as f32 - ax, pair[1].1 as f32 - ay);
                        let t =
                            (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
                        d = d.min((x - ax - dx * t).powi(2) + (y - ay - dy * t).powi(2));
                    }
                }
                ((1.25 - d.sqrt()).clamp(0., 1.) * 255.) as u8
            })
        })
    })
}
fn blend(bg: u32, fg: u32, a: u8) -> u32 {
    let a = u32::from(a);
    let c = |s: u32| (((bg >> s & 255) * (255 - a) + (fg >> s & 255) * a + 127) / 255) << s;
    c(0) | c(8) | c(16)
}
pub(super) unsafe fn rounded(dc: HDC, [x, y, w, h]: [i32; 4], r: i32, bg: u32, fg: u32) {
    fill(dc, x + r, y, w - 2 * r, h, fg);
    fill(dc, x, y + r, r, h - 2 * r, fg);
    fill(dc, x + w - r, y + r, r, h - 2 * r, fg);
    for i in 0..r {
        for j in 0..r {
            let d = ((r - i) as f32 - 0.5).hypot((r - j) as f32 - 0.5);
            let color = blend(bg, fg, ((r as f32 + 0.5 - d).clamp(0., 1.) * 255.) as u8);
            for xx in [x + i, x + w - 1 - i] {
                for yy in [y + j, y + h - 1 - j] {
                    SetPixelV(dc, xx, yy, color);
                }
            }
        }
    }
}

pub(super) unsafe fn draw(ui: &Overlay, dc: HDC, l: i32) {
    fill(dc, l + 6, TITLE - 3, SIDE - 6, H - TITLE - 3, PANEL);
    fill(dc, l + SIDE, TITLE - 3, 1, H - TITLE - 3, 0x302d2b);
    fill(dc, l + 19, 394, SIDE - 33, 1, 0x353130);
    let spacing = SetTextCharacterExtra(dc, 1);
    text(dc, l + 23, 112, "TRAINING", 10, 0x9c948d);
    SetTextCharacterExtra(dc, spacing);
    fill(dc, l + 88, 112, SIDE - 104, 1, 0x36312e);
    for (i, (action, cy, name)) in ITEMS.into_iter().enumerate() {
        let selected = match action {
            Action::Page(p) => !ui.config_open && ui.page == p,
            Action::TreadmillPage => !ui.config_open && matches!(ui.page, Some(5 | 6)),
            Action::Config => ui.config_open,
            _ => false,
        };
        let hot = ui.hot == Some(action);
        let bg = if selected {
            ACTIVE
        } else if hot {
            HOVER
        } else {
            PANEL
        };
        if selected || hot {
            rounded(dc, [l + 13, cy - 17, SIDE - 21, 35], 6, PANEL, bg);
        }
        if selected {
            rounded(dc, [l + 13, cy - 6, 3, 13], 1, bg, ACCENT);
        }
        let icon = if selected {
            ACCENT
        } else if hot {
            TEXT
        } else {
            0xb8afa7
        };
        let symbol = match action {
            Action::Config => 8,
            Action::TreadmillPage => 7,
            _ => i,
        };
        draw_icon(dc, l + 23, cy, symbol, bg, icon);
        text(
            dc,
            l + 47,
            cy,
            name,
            13,
            if selected {
                0xc6c4ff
            } else if hot {
                TEXT
            } else {
                0xdcd8d5
            },
        );
        if matches!(action,Action::Page(Some(n)) if ui.stats.active==Some(n))
            || (action == Action::TreadmillPage && matches!(ui.stats.active, Some(5 | 6)))
        {
            rounded(dc, [l + SIDE - 18, cy - 3, 6, 6], 3, bg, ACCENT);
        }
    }
}
pub(super) unsafe fn draw_icon(dc: HDC, x: i32, cy: i32, i: usize, bg: u32, fg: u32) {
    for (j, &a) in masks()[i].iter().enumerate() {
        if a > 0 {
            SetPixelV(
                dc,
                x + (j % 16) as i32,
                cy - 8 + (j / 16) as i32,
                blend(bg, fg, a),
            );
        }
    }
}

#[test]
fn sidebar_hitboxes_match_rows() {
    for (i, (action, cy, _)) in ITEMS.iter().enumerate() {
        for y in cy - 12..=cy + 12 {
            assert_eq!(hit(y), Some(*action));
        }
        assert!(masks()[i].iter().any(|&a| a > 128));
    }
    for y in [112, 325, 394] {
        assert_eq!(hit(y), None);
    }
}
