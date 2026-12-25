mod activity;
pub(super) mod numbers;
pub(super) mod settings;
mod sidebar;
mod striking;
mod training;
mod widgets;
use super::*;
use crate::stats::{MODES, clock};
use crate::treadmill::{Change as TreadmillChange, Pacing};

const TEXT: u32 = 0xeeeeee;
const MUTED: u32 = 0xaaaaaa;
const LINE: u32 = 0x303030;
const SIDE: i32 = 164;
const ACCENT: u32 = 0x6260ff;
const SPEED: u32 = 0xffabbb;
const MENU: [&str; 7] = [
    "Striking Power",
    "Striking Speed",
    "Bench Press",
    "Barbell Squat",
    "Solo Durability",
    "Stamina",
    "Running Speed",
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Close,
    Minimize,
    Page(Option<usize>),
    PickSpot(Shop),
    ClearSpot(Shop),
    UseShop(Shop),
    TestFood,
    UseLift(usize),
    LiftLevel(usize, u8),
    TreadmillPage,
    TreadmillStat(usize),
    UseTreadmill(usize),
    Treadmill(usize, TreadmillChange),
    Protein(usize),
    PreviewSpot(Shop),
    SpeedDelay(usize),
    SpeedGoal(bool),
    Auto(usize),
    AutoAll,
    Config,
    Jump(usize),
    ShowUpdates,
    Update(updates::Command),
    Scrollbar,
    ReplayBind,
    ReplayClear,
    ReplayTrigger(replay::Trigger),
    CombatTest(crate::combat::Test),
    PlayerListVideo,
    Power(i32),
    EscapeToggle,
    LogMode(crate::combat::LogMode),
    CombatHp(bool, i8),
    Reset(bool),
    ResetKey,
    Event(usize),
    Strike(crate::strike::Control),
    Record,
    SaveClip,
    Paste,
    NotifyToggle,
    ResetInterval,
    MonitorToggle,
    MonitorInterval,
    MonitorNow(bool),
    Clear,
    Bind,
    Threshold(bool, i8),
    Number(numbers::Number),
    FoodTrack(bool, i32),
    ResetDelays,
    Segment(usize),
    DashboardTab(bool),
    ExpandActivity,
    Day(u32),
    Grip,
    Title,
}

fn grouped(times: [u64; 7]) -> [u64; 6] {
    [
        times[0],
        times[1],
        times[2],
        times[3],
        times[4],
        times[5] + times[6],
    ]
}
// Shared hit boxes for painting and clicking.
fn treadmill_stats(end: i32) -> [(i32, i32, usize, &'static str); 2] {
    [
        (end - 228, end - 136, 5, MENU[5]),
        (end - 136, end, 6, MENU[6]),
    ]
}
fn treadmill_choices(left: i32, end: i32) -> impl Iterator<Item = (i32, i32, u8, &'static str)> {
    let start = left + 47;
    let first = start + 91;
    std::iter::once((start, first, 0, "Highest")).chain(
        ["1", "2", "3", "4", "5"]
            .into_iter()
            .enumerate()
            .map(move |(i, name)| {
                let x = |k: i32| first + (end - first) * k / 5;
                (x(i as i32), x(i as i32 + 1), i as u8 + 1, name)
            }),
    )
}

fn treadmill_modes(left: i32, end: i32) -> impl Iterator<Item = (i32, i32, Pacing)> {
    [Pacing::Optimal, Pacing::FullStart, Pacing::NoStamCheck]
        .into_iter()
        .enumerate()
        .map(move |(i, p)| {
            let x = |k: i32| left + (end - left) * k / 3;
            (x(i as i32), x(i as i32 + 1), p)
        })
}

fn lift_choices(
    mode: usize,
    left: i32,
    end: i32,
) -> impl Iterator<Item = (i32, i32, Action, &'static str)> {
    let start = left + 47;
    let numbers = start + 67;
    let width = end - 136 - numbers;
    std::iter::once((start, numbers, Action::LiftLevel(mode, 0), "Highest"))
        .chain(
            ["1", "2", "3", "4", "5", "6"]
                .into_iter()
                .enumerate()
                .map(move |(i, name)| {
                    (
                        numbers + width * i as i32 / 6,
                        numbers + width * (i as i32 + 1) / 6,
                        Action::LiftLevel(mode, i as u8 + 1),
                        name,
                    )
                }),
        )
        .chain(std::iter::once((
            end - 126,
            end,
            Action::Protein(mode),
            "Protein",
        )))
}
pub(super) fn target(open: bool, page: Option<usize>, l: i32, x: i32, y: i32) -> Option<Action> {
    let r = W - l;
    if !(l..r).contains(&x) {
        return None;
    }
    if (0..TITLE).contains(&y) {
        if (r - 44..r - 6).contains(&x) {
            return Some(Action::Grip);
        }
        if open {
            for (i, a) in [Action::Close, Action::Minimize].into_iter().enumerate() {
                if (x - l - 26 - i as i32 * 23).abs() <= 10 && (y - TITLE / 2).abs() <= 11 {
                    return Some(a);
                }
            }
            if (x - W / 2).abs() > 144 {
                return None;
            }
        }
        return Some(Action::Title);
    }
    if !open {
        return None;
    }
    if x < l + SIDE {
        return sidebar::hit(y);
    } else if let Some(i) = page
        && (l + SIDE + 18..r - 20).contains(&x)
    {
        let end = r - 20;
        if matches!(i, 2 | 3) && (103..137).contains(&y) {
            return lift_choices(i, l + SIDE + 18, end)
                .find(|(a, b, _, _)| (*a..*b).contains(&x))
                .map(|(_, _, action, _)| action);
        }
        if matches!(i, 2 | 3) && (369..407).contains(&y) {
            return Some(Action::UseLift(i));
        }
        if matches!(i, 5 | 6) {
            if (103..137).contains(&y) {
                return treadmill_choices(l + SIDE + 18, end)
                    .find(|(a, b, _, _)| (*a..*b).contains(&x))
                    .map(|(_, _, n, _)| Action::Treadmill(i, TreadmillChange::Level(n)));
            }
            if (144..176).contains(&y) {
                return treadmill_modes(l + SIDE + 18, end)
                    .find(|(a, b, _)| (*a..*b).contains(&x))
                    .map(|(_, _, p)| Action::Treadmill(i, TreadmillChange::Pacing(p)));
            }
            if (369..407).contains(&y) {
                return Some(Action::UseTreadmill(i));
            }
        }
        if (240..277).contains(&y) {
            return Some(Action::Auto(i));
        }
    }
    None
}

// Sample each pixel on an 8x8 grid once, using half-subpixel units.
fn button_mask() -> &'static [[u32; 14]; 14] {
    static MASK: std::sync::OnceLock<[[u32; 14]; 14]> = std::sync::OnceLock::new();
    MASK.get_or_init(|| {
        std::array::from_fn(|y| {
            std::array::from_fn(|x| {
                let mut hits = 0;
                for sy in 0..8 {
                    for sx in 0..8 {
                        let dx = (x as i32 - 7) * 16 + 2 * sx + 1;
                        let dy = (y as i32 - 7) * 16 + 2 * sy + 1;
                        if dx * dx + dy * dy <= 112 * 112 {
                            hits += 1;
                        }
                    }
                }
                hits
            })
        })
    })
}

unsafe fn window_button(dc: HDC, cx: i32, cy: i32, color: u32) {
    for (y, row) in button_mask().iter().enumerate() {
        for (x, &coverage) in row.iter().enumerate() {
            if coverage == 0 {
                continue;
            }
            // Blend against the opaque #101010 title bar.
            let channel = |shift: u32| {
                (((color >> shift & 255) * coverage + 16 * (64 - coverage) + 32) / 64) << shift
            };
            SetPixelV(
                dc,
                cx - 7 + x as i32,
                cy - 7 + y as i32,
                channel(0) | channel(8) | channel(16),
            );
        }
    }
}

#[test]
fn button_edges_are_symmetric_and_antialiased() {
    let mask = button_mask();
    assert_eq!(mask[0][0], 0);
    assert_eq!(mask[6][6], 64);
    assert!(mask[0].iter().any(|v| (1..64).contains(v)));
    for y in 0..14 {
        for x in 0..14 {
            assert_eq!(mask[y][x], mask[13 - y][x]);
            assert_eq!(mask[y][x], mask[y][13 - x]);
        }
    }
}

fn combat_tests(
    left: i32,
    end: i32,
) -> impl Iterator<Item = (i32, i32, crate::combat::Test, &'static str)> {
    use crate::combat::Test::*;
    let width = (end - left + 6) / 4;
    [
        (Movement, "Test run"),
        (Turn, "Test turn"),
        (List, "Test list"),
        (RunList, "Run + list"),
    ]
    .into_iter()
    .enumerate()
    .map(move |(i, (t, name))| (left + i as i32 * width, width - 6, t, name))
}
impl Overlay {
    pub(super) fn hit(&self, x: i32, y: i32) -> Option<Action> {
        // Title, grip and window buttons always take precedence over page
        // content. The activity grid returns None outside its own cells.
        if y < TITLE || !self.open {
            let inset = if self.open { 0 } else { (W - BAR) / 2 };
            return target(self.open, self.page, inset, x, y);
        }
        if x >= SIDE {
            let end = W - 20;
            if !self.config_open
                && let Some(i @ (5 | 6)) = self.page
                && (63..95).contains(&y)
            {
                if (end - 293..end - 236).contains(&x)
                    && (65..93).contains(&y)
                    && self.treadmill.has_timing(i)
                {
                    return Some(Action::Treadmill(i, TreadmillChange::Reset));
                }
                return treadmill_stats(end)
                    .into_iter()
                    .find(|&(a, b, _, _)| (a..b).contains(&x))
                    .map(|(_, _, m, _)| Action::TreadmillStat(m));
            }
            if !self.config_open
                && let Some(mode @ (0 | 1)) = self.page
                && !(mode == 0 && self.strike.confirm_m1)
                && let Some(action) = striking::limit_hit(mode, end, x, y)
            {
                return Some(action);
            }
            if !self.config_open
                && let Some(shop) = self.page.and_then(Shop::for_mode)
            {
                let left = SIDE + 18;
                if (left..end).contains(&x) {
                    if (108..136).contains(&y) {
                        if x >= end - 106 {
                            return Some(Action::PickSpot(shop));
                        }
                        if self.shop_spot(shop).is_some() {
                            if (end - 194..end - 112).contains(&x) {
                                return Some(Action::PreviewSpot(shop));
                            }
                            if (end - 252..end - 200).contains(&x) {
                                return Some(Action::ClearSpot(shop));
                            }
                        }
                    }
                    if shop == Shop::Solo
                        && self.eat.config.enabled[crate::solo::MODE]
                        && (end - 150..end - 62).contains(&x)
                        && (244..272).contains(&y)
                    {
                        return Some(Action::TestFood);
                    }
                    if shop == Shop::Speed
                        && self.speed.custom_delays()
                        && (148..176).contains(&y)
                        && (end - 73..end).contains(&x)
                    {
                        return Some(Action::ResetDelays);
                    }
                    if shop == Shop::Speed && (178..230).contains(&y) {
                        for i in 0..5 {
                            let a = left + (end - left) * i / 5 + 2;
                            let b = left + (end - left) * (i + 1) / 5 - 2;
                            if (a..b).contains(&x) {
                                return Some(Action::SpeedDelay(i as usize));
                            }
                        }
                    }
                    if (369..407).contains(&y) {
                        return Some(Action::UseShop(shop));
                    }
                }
                if y < 240 {
                    return None;
                }
            }
            if !self.config_open && self.page == Some(0) {
                let action = striking::hit(&self.strike, SIDE + 18, end, x, y);
                if action.is_some() || self.strike.panel != crate::strike::Panel::Training {
                    return action.map(Action::Strike);
                }
            }
            if self.config_open {
                return settings::hit(self, x, y);
            }
            if self.page.is_some()
                && let Some(a) = training::food_hit(self, end, x, y)
            {
                return Some(a);
            }
        }
        if self.page.is_none() && !self.config_open {
            let left = SIDE + 18;
            let end = W - 20;
            if (left..end).contains(&x) && (180..214).contains(&y) {
                return Some(Action::DashboardTab(x >= (left + end) / 2));
            }
            if !self.breakdown && x >= left {
                if (end - 98..end).contains(&x) && (356..383).contains(&y) {
                    return Some(Action::ExpandActivity);
                }
                let today = self.stats.activity.today;
                return if self.expanded_activity {
                    activity::hit(left, end, x, y, today)
                } else {
                    activity::week_hit(left, end, x, y, today)
                }
                .map(Action::Day);
            }
            let dx = x - (SIDE + 18 + 100);
            let dy = y - 327;
            if (64 * 64..=89 * 89).contains(&(dx * dx + dy * dy)) {
                let data = self.stats.total.modes;
                if let Some(i) = segment(&data, angle(dx as f64, dy as f64)) {
                    return Some(Action::Segment(i));
                }
            }
        }
        target(true, self.page, 0, x, y)
    }
    pub(super) unsafe fn grip(&self, dc: HDC, r: i32) {
        let c = if self.hot == Some(Action::Grip) {
            TEXT
        } else {
            0x777777
        };
        for i in 0..2 {
            for j in 0..3 {
                fill(dc, r - 29 + i * 6, TITLE / 2 - 7 + j * 6, 3, 3, c);
            }
        }
    }
    pub(super) unsafe fn dashboard(&self, dc: HDC) {
        let l = 0;
        let r = W - l;
        let left = l + SIDE + 18;
        let end = r - 20;
        let mid = (left + end) / 2;
        let stats = &self.stats;
        fill(dc, l + 5, 5, r - l - 10, H - 10, 0x414141);
        fill(dc, l + 6, 6, r - l - 12, H - 12, 0x101010);
        corners(dc, l, 0, r - l, H, 10, TEXT);
        fill(dc, l + 12, TITLE - 4, r - l - 24, 1, LINE);
        sidebar::draw(self, dc, l);
        window::draw_logo(dc, W / 2 - 92, TITLE / 2 - 12, 24);
        label(
            dc,
            W / 2,
            TITLE / 2,
            APP_NAME,
            18,
            if self.hot == Some(Action::Title) {
                0xffffff
            } else {
                TEXT
            },
        );
        self.grip(dc, r);
        if self.recorder.enabled() {
            text(dc, l + 76, TITLE / 2, "REC", 13, 0x575fff);
        }
        for (i, (color, symbol, a)) in [
            (0x575fff, "×", Action::Close),
            (0x2ebcff, "−", Action::Minimize),
        ]
        .iter()
        .enumerate()
        {
            let x = l + 26 + i as i32 * 23;
            window_button(dc, x, TITLE / 2, *color);
            if self.hot == Some(*a) {
                label(dc, x, TITLE / 2 - 1, symbol, 14, 0x101010);
            }
        }
        if let Some(alert) = self.combat.alert() {
            right(dc, r - 49, 26, &alert, 13, 0x8080ff);
        } else if stats.failed || self.combat.failed {
            right(dc, r - 49, 26, "Save failed", 12, 0x8888ff);
        } else if let Some(i) = stats.active {
            right(dc, r - 49, 26, MENU[i], 12, ACCENT);
        } else if self.updates.has_update() {
            right(dc, r - 49, 26, "Update available in settings", 12, ACCENT);
        } else if self.updates.folder().is_some() {
            right(dc, r - 49, 26, "Update ready in settings", 12, ACCENT);
        }
        if self.config_open {
            settings::draw(self, dc);
            return;
        }
        if let Some(i) = self.page {
            training::draw(self, dc, left, end, i);
            return;
        }
        {
            activity::summary(self, dc, left, end);
            widgets::panel(dc, [left, 180, end - left, 34], &[]);
            for (a, b, s, tab) in [
                (left, mid, "Activity", false),
                (mid, end, "Breakdown", true),
            ] {
                widgets::segment_button(
                    dc,
                    [a, 197, b - a],
                    s,
                    self.breakdown == tab,
                    self.hot == Some(Action::DashboardTab(tab)),
                );
            }
            if !self.breakdown {
                activity::draw(self, dc, left, end);
                return;
            }
            let data = stats.total.modes;
            let sum = data.iter().sum::<u64>();
            let times = grouped(data);
            let selected = match self.hot {
                Some(Action::Segment(i)) if data[i] > 0 => Some(i),
                _ => None,
            };
            let cx = left + 100;

            widgets::panel(dc, [mid - 4, 236, end - mid + 4, 184], &[]);
            ring(dc, cx, 327, &data, selected);
            label(dc, cx, 315, &clock(sum), 21, TEXT);
            label(dc, cx, 340, "Total training", 12, MUTED);
            let x = mid + 10;
            if sum == 0 {
                text(dc, x, 297, "No training yet", 18, TEXT);
                text(dc, x, 327, "Start Auto to track", 14, MUTED);
                text(dc, x, 348, "your farming time.", 14, MUTED);
            } else {
                let top = (0..6).max_by_key(|&i| times[i]).unwrap();
                let (name, time, color) = match selected {
                    Some(i) => (MENU[i], data[i], COLORS[i]),
                    None if top == 5 => ("Treadmill", times[5], TEXT),
                    None => (MENU[top], times[top], COLORS[top]),
                };
                fill(dc, x, 261, 8, 8, color);
                text(
                    dc,
                    x + 16,
                    265,
                    if selected.is_some() {
                        "SELECTED MODE"
                    } else {
                        "MOST USED"
                    },
                    11,
                    MUTED,
                );
                text(dc, x, 294, name, 19, TEXT);
                text(dc, x, 327, &clock(time), 24, TEXT);
                text(
                    dc,
                    x,
                    353,
                    &format!("{:.1}% of training time", 100. * time as f64 / sum as f64),
                    14,
                    MUTED,
                );
                if selected.is_some_and(|i| i >= 5) || (selected.is_none() && top == 5) {
                    fill(dc, x, 386, 8, 8, ACCENT);
                    text(dc, x + 13, 390, "Stamina", 12, MUTED);
                    fill(dc, x + 77, 386, 8, 8, SPEED);
                    text(dc, x + 90, 390, "Running speed", 12, MUTED);
                } else {
                    text(dc, x, 390, "Hover over the ring for details", 13, MUTED);
                }
            }
        }
    }
}

// Keep the treadmill portions adjacent while ranking them as one activity.
const COLORS: [u32; 7] = [
    0xf5ede8, 0xffbf86, 0x83b7f6, 0xc68ff2, 0x8dd8ef, ACCENT, SPEED,
];
fn angle(x: f64, y: f64) -> f64 {
    (x.atan2(-y) / std::f64::consts::TAU).rem_euclid(1.)
}
fn segment(data: &[u64; 7], fraction: f64) -> Option<usize> {
    let mut offset = fraction * data.iter().sum::<u64>() as f64;
    data.iter().position(|&ms| {
        offset -= ms as f64;
        offset < 0.
    })
}

unsafe fn ring(dc: HDC, cx: i32, cy: i32, data: &[u64; 7], selected: Option<usize>) {
    // Draw the ring in one bitmap with blended edges and fine outer ticks.
    const D: i32 = 198;
    let mut pixels = vec![0x101010u32; (D * D) as usize];
    for (index, pixel) in pixels.iter_mut().enumerate() {
        let x = (index as i32 % D - D / 2) as f64 + 0.5;
        let y = (index as i32 / D - D / 2) as f64 + 0.5;
        let r = (x * x + y * y).sqrt();
        if !(63.0..99.0).contains(&r) {
            continue;
        }
        let a = angle(x, y);
        let (color, coverage) = if r > 90. {
            let tick = (a * 60.).round();
            let major = tick as i32 % 5 == 0;
            let arc = (a * 60. - tick).abs() * 10.;
            let length = if major { 98. } else { 95. };
            (
                if major { 0x999999 } else { 0x555555 },
                (1.1 - arc).min(length - r).min(r - 91.),
            )
        } else {
            let i = segment(data, a);
            let hot = selected.is_some() && selected == i;
            let outer = if hot { 89. } else { 85. };
            let color = i.map_or(0x292929, |k| COLORS[k]);
            (
                color,
                (outer - r).min(r - 64.) * if selected.is_some() && !hot { 0.55 } else { 1. },
            )
        };
        let mut alpha = coverage.clamp(0., 1.);
        if r <= 90. && selected.is_some() && segment(data, a) != selected {
            alpha = alpha.min(0.55);
        }
        let blend =
            |shift: u32| (16. + (((color >> shift) & 255u32) as f64 - 16.) * alpha).round() as u32;
        *pixel = blend(0) << 16 | blend(8) << 8 | blend(16);
    }
    let mut info = BITMAPINFO::default();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = D;
    info.bmiHeader.biHeight = -D;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    SetDIBitsToDevice(
        dc,
        cx - D / 2,
        cy - D / 2,
        D as u32,
        D as u32,
        0,
        0,
        0,
        D as u32,
        pixels.as_ptr().cast(),
        &info,
        DIB_RGB_COLORS,
    );
}

#[test]
fn ring_matches_hover_and_excludes_empty_modes() {
    let data = [1000, 0, 0, 0, 23, 1000, 2000];
    assert_eq!(segment(&data, 0.1), Some(0));
    assert_eq!(segment(&data, 0.35), Some(5));
    assert_eq!(segment(&data, 0.9), Some(6));
    assert_eq!(segment(&[0; 7], 0.), None);
    assert_eq!(angle(1., 0.), 0.25);
}

unsafe fn text(dc: HDC, x: i32, y: i32, s: &str, size: i32, c: u32) {
    aligned(dc, x, y, s, size, c, false)
}
unsafe fn right(dc: HDC, x: i32, y: i32, s: &str, size: i32, c: u32) {
    aligned(dc, x, y, s, size, c, true)
}
unsafe fn aligned(dc: HDC, x: i32, y: i32, s: &str, size: i32, c: u32, right: bool) {
    if s.is_empty() {
        return;
    }
    let face = if s.contains(':') {
        w!("Consolas")
    } else {
        w!("Segoe UI")
    };
    let font = CreateFontW(
        -size,
        0,
        0,
        0,
        if size >= 16 { 600 } else { 400 },
        0,
        0,
        0,
        1,
        0,
        0,
        4,
        0,
        face,
    );
    let old = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, c);
    let data: Vec<_> = s.encode_utf16().collect();
    let mut rect = RECT {
        left: if right { 0 } else { x },
        right: if right { x } else { W },
        top: y - 18,
        bottom: y + 18,
    };
    DrawTextW(
        dc,
        data.as_ptr(),
        data.len() as i32,
        &mut rect,
        DT_SINGLELINE | DT_VCENTER | if right { DT_RIGHT } else { DT_LEFT },
    );
    SelectObject(dc, old);
    DeleteObject(font);
}

#[test]
fn each_station_page_starts_its_own_loop() {
    let inset = 0;
    for i in 0..7 {
        let expected = match i {
            2 | 3 => Some(Action::UseLift(i)),
            5 | 6 => Some(Action::UseTreadmill(i)),
            _ => None,
        };
        assert_eq!(target(true, Some(i), inset, W / 2, 387), expected);
        assert_eq!(target(false, Some(i), inset, W / 2, 387), None);
        assert_eq!(target(true, Some(i), inset, W / 2, 407), None);
        assert_eq!(
            target(true, Some(i), inset, W / 2, 258),
            Some(Action::Auto(i))
        );
    }
}

#[test]
fn both_treadmill_pages_offer_optimal_and_five_level_hitboxes() {
    let inset = 0;
    let left = inset + SIDE + 18;
    let end = W - inset - 20;
    for mode in [5, 6] {
        let mut count = 0;
        for (a, b, n, _) in treadmill_choices(left, end) {
            assert!(b - a >= 31);
            for x in [a, (a + b) / 2, b - 1] {
                assert_eq!(
                    target(true, Some(mode), inset, x, 120),
                    Some(Action::Treadmill(mode, TreadmillChange::Level(n)))
                );
                assert_eq!(target(false, Some(mode), inset, x, 120), None);
            }
            count += 1;
        }
        assert_eq!(count, 6);
        let mut choices = 0;
        for (a, b, p) in treadmill_modes(left, end) {
            for x in [a, (a + b) / 2, b - 1] {
                for y in [144, 159, 175] {
                    assert_eq!(
                        target(true, Some(mode), inset, x, y),
                        Some(Action::Treadmill(mode, TreadmillChange::Pacing(p)))
                    );
                    assert_eq!(target(false, Some(mode), inset, x, y), None);
                    assert_eq!(target(true, Some(2), inset, x, y), None);
                }
            }
            choices += 1;
        }
        assert_eq!(choices, 3);
    }
}
#[test]
fn only_grip_drags_and_chart_is_read_only() {
    let l = 0;
    assert_eq!(target(true, None, l, W / 2 + 120, 34), Some(Action::Title));
    assert_eq!(target(true, None, l, W - l - 24, 24), Some(Action::Grip));
    assert_eq!(target(true, None, l, W / 2, 200), None);
    for mode in 0..7 {
        assert_eq!(target(true, Some(mode), l, W / 2, 200), None);
    }
    assert_eq!(grouped([0, 0, 0, 0, 0, 24, 37])[5], 61);
}

#[test]
fn level_and_protein_hitboxes_match_the_painted_choices() {
    let inset = 0;
    for mode in [2, 3] {
        let left = inset + SIDE + 18;
        let end = W - inset - 20;
        let mut choices = 0;
        for (a, b, action, _) in lift_choices(mode, left, end) {
            assert!(b - a >= 28);
            for x in [a, (a + b) / 2, b - 1] {
                assert_eq!(target(true, Some(mode), inset, x, 120), Some(action));
                assert_eq!(target(false, Some(mode), inset, x, 120), None);
                assert_eq!(target(true, Some(4), inset, x, 120), None);
            }
            choices += 1;
        }
        assert_eq!(choices, 8);
    }
}

#[test]
fn treadmill_is_one_destination_with_two_separate_targets() {
    let mut ui = Overlay::new(null_mut(), null_mut(), 800).unwrap();
    ui.open = true;
    ui.startup = false;
    ui.animating = false;
    let entries = (TITLE..H)
        .filter(|&y| ui.hit(70, y) == Some(Action::TreadmillPage))
        .collect::<Vec<_>>();
    assert_eq!(entries, (328..=362).collect::<Vec<_>>());
    assert!(!(TITLE..H).any(|y| matches!(ui.hit(70, y), Some(Action::Page(Some(5 | 6))))));
    for shown in [5, 6] {
        ui.page = Some(shown);
        for (a, b, mode, _) in treadmill_stats(W - 20) {
            for x in [a, (a + b) / 2, b - 1] {
                assert_eq!(ui.hit(x, 79), Some(Action::TreadmillStat(mode)));
            }
        }
        assert_eq!(ui.hit(660, 258), Some(Action::Auto(shown)));
        assert_eq!(ui.hit(350, 386), Some(Action::UseTreadmill(shown)));
        assert_eq!(ui.hit(300, 299), Some(Action::FoodTrack(false, W - 20)));
        assert_eq!(
            ui.hit(W - 100, 336),
            Some(Action::Number(numbers::Number::Hunger(true)))
        );
    }
}
