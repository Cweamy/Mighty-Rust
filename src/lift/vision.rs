use super::{GET_UP, Point};

use crate::recording::capture::Area;

// The common spawn area, aligned with the original five-pixel seed grid.
// Keep room on each side for measuring the outer edge of a large circle.
// The bitmap also contains the hunger meter, timer and Leave button.
pub(super) const CENTER: Area = Area {
    x: 232,
    y: 157,
    w: 340,
    h: 260,
};
pub(super) const CROP: Area = Area {
    x: 8,
    y: 96,
    w: 640,
    h: 392,
};

#[test]
fn food_is_blocked_even_when_the_station_loses_its_leave_button() {
    let mut f = crate::eat::vision::Frame(vec![0; 800 * 599]);
    assert!(clear_for_food(&f));
    for y in 316..327 {
        f.0[800 * y + 324..800 * y + 476].fill(0x696969);
        f.0[800 * y + 390..800 * y + 410].fill(0xffffff);
    }
    assert!(!clear_for_food(&f));
    f.0.fill(0);
    for y in 455..480 {
        f.0[y * 800 + 395..y * 800 + 406].fill(0x22cc55);
    }
    assert!(!clear_for_food(&f));
}

// The normal fast reader gates timer and targets on Leave. For food,
// even a partially vanished station needs to veto the center click.
pub(crate) fn clear_for_food(frame: &crate::eat::vision::Frame) -> bool {
    let bytes: Vec<_> = frame.0.iter().flat_map(|p| p.to_le_bytes()).collect();
    let s = Screen::full(&bytes);
    if s.leave()
        || s.menu().is_some()
        || s.hand().is_some()
        || s.timer().is_some()
        || s.target(None, None, true).is_some()
    {
        return false;
    }
    // A single visible weight row is already enough to veto a food click.
    !LEVELS.into_iter().any(|y| {
        let mut ends = 0;
        let mut ink = 0;
        for j in y - 5..=y + 5 {
            for x in 324..476 {
                let (r, g, b) = s.rgb(x, j);
                if !(345..455).contains(&x) {
                    ends += usize::from(
                        (55..=140).contains(&r) && r.max(g).max(b) - r.min(g).min(b) < 12,
                    );
                } else {
                    ink +=
                        usize::from(r.min(g).min(b) > 158 || (r > 150 && r - g > 74 && r - b > 74));
                }
            }
        }
        ends >= 310 && ink >= 50
    })
}

pub(crate) struct Screen<'a> {
    bytes: &'a [u8],
    area: Area,
}
type Color = (i32, i32, i32);
pub(super) const LEVELS: [i32; 6] = [229, 260, 291, 321, 352, 383];
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Timer {
    Single,
    Double,
}
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct View {
    pub menu: Option<u8>, // 0 means that the whole column is locked
    pub cash: Option<Cash>,
    pub hand: Option<Point>,
    pub stamina: Option<u8>, // validated blue pixels, out of 232
    pub target: Option<Point>,
    pub timer: Option<Timer>,
    pub leave: bool,
}
impl View {
    pub fn full_stamina(self) -> bool {
        self.stamina == Some(crate::combat::STAMINA_AREA.w as u8)
    }
}
// A cropped or hidden balance is unknown. Only the number of whole-dollar
// digits matters for the $100 station. Keep the green ink for change detection.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cash([u16; 80]);
impl Cash {
    pub fn short(&self) -> bool {
        // Decimal points are isolated green marks on the bottom two rows.
        let point = (3..=17).find(|&i| {
            self.0[i - 1] == 0
                && self.0[i] & 0x100 != 0
                && self.0[i] & 0x7f == 0
                && (self.0[i + 1] == 0 || (self.0[i + 1] & 0x7f == 0 && self.0[i + 2] == 0))
        });
        let whole = &self.0[..point.unwrap_or(self.0.len())];
        // Repeated narrow 1s can fit in the same width as two wide digits.
        // Check separate full-height glyphs before treating the amount as low.
        let digits = whole
            .split(|&c| c == 0)
            .filter(|run| run.len() >= 2 && run.iter().fold(0u16, |a, b| a | b).count_ones() >= 8)
            .count();
        let width = whole.iter().rposition(|&col| col != 0).map_or(0, |i| i + 1);
        (1..=2).contains(&digits)
            && (3..=15).contains(&width)
            && whole.iter().map(|v| v.count_ones()).sum::<u32>() >= 8
    }
    pub fn changed(&self, other: Self) -> bool {
        // Ignore a few antialiasing pixels on the translucent HUD.
        self.0
            .iter()
            .zip(other.0)
            .map(|(a, b)| (a ^ b).count_ones())
            .sum::<u32>()
            >= 16
    }
}
pub(super) fn safe((x, y): Point) -> bool {
    (4..796).contains(&x)
        && (5..594).contains(&y)
        && !((344..=456).contains(&x) && (425..=448).contains(&y))
}
fn yellow((r, g, b): Color) -> bool {
    r >= 126 && g >= 120 && (r - g).abs() <= 23 && r - b > 66 && g - b > 60
}
fn green((r, g, b): Color) -> bool {
    g >= 165 && g - r >= 74 && g - b >= 55 && b - r > 12 && b - r < 50
}
impl<'a> Screen<'a> {
    pub fn full(bytes: &'a [u8]) -> Self {
        Self::new(bytes, Area::CLIENT)
    }
    pub fn new(bytes: &'a [u8], area: Area) -> Self {
        debug_assert!(area == CROP || area == Area::CLIENT);
        debug_assert_eq!(bytes.len(), area.len());
        Self { bytes, area }
    }
    #[inline]
    pub(crate) fn rgb(&self, x: i32, y: i32) -> Color {
        debug_assert!(
            self.area.contains(x, y),
            "pixel {x},{y} outside {:?}",
            self.area
        );
        let i = (((y - self.area.y) * self.area.w + x - self.area.x) * 4) as usize;
        (
            self.bytes[i + 2] as i32,
            self.bytes[i + 1] as i32,
            self.bytes[i] as i32,
        )
    }
    pub fn hunger(&self) -> Option<u8> {
        crate::eat::vision::Frame::meter_from(|x, y| self.rgb(x, y))
    }
    pub fn cash(&self) -> Option<Cash> {
        let ink = |x, y| {
            let (r, g, b) = self.rgb(x, y);
            g >= 112 && g - r > 66 && g - b > 66
        };
        if !(133..=144).all(|y| ink(151, y)) || !ink(149, 137) || !ink(154, 141) {
            return None;
        }
        let mut cols = [0u16; 80];
        for (i, col) in cols.iter_mut().enumerate() {
            for y in 135..=143 {
                *col |= u16::from(ink(156 + i as i32, y)) << (y - 135);
            }
        }
        // Stop before unrelated green scenery beyond the money label.
        if let Some(end) = cols.windows(6).position(|w| w.iter().all(|&a| a == 0)) {
            cols[end..].fill(0);
        }
        let rows = cols[..8].iter().fold(0, |a, b| a | b);
        (rows.count_ones() >= 8).then_some(Cash(cols))
    }
    fn leave(&self) -> bool {
        let mut red = 0;
        for y in 431..443 {
            for x in 352..448 {
                let (r, g, b) = self.rgb(x, y);
                red +=
                    i32::from((r - 149).abs() < 14 && (g - 73).abs() < 14 && (b - 73).abs() < 14);
            }
            if red >= 240 {
                return true;
            }
        }
        false
    }
    // Only accept a complete, contiguous white prefix followed by red rows.
    // A fading or obstructed menu must not result in a lower paid selection.
    fn menu(&self) -> Option<u8> {
        let mut best = 0;
        for (i, y) in LEVELS.into_iter().enumerate() {
            let mut gray = 0;
            let mut white = 0;
            let mut red = 0;
            // Disprove the menu on its plain button ends before reading any text.
            for j in y - 5..=y + 5 {
                for x in (324..345).chain(455..476) {
                    let (r, g, b) = self.rgb(x, j);
                    gray += i32::from(
                        (55..=140).contains(&r) && r.max(g).max(b) - r.min(g).min(b) < 12,
                    );
                }
                if gray + (y + 5 - j) * 42 < 310 {
                    return None;
                }
            }
            for j in y - 5..=y + 5 {
                for x in 345..455 {
                    let (r, g, b) = self.rgb(x, j);
                    white +=
                        i32::from(r.min(g).min(b) > 158 && r.max(g).max(b) - r.min(g).min(b) < 32);
                    red += i32::from(r > 150 && r - g > 74 && r - b > 74);
                }
            }
            if white >= 70 && red < 20 && best == i as u8 {
                best += 1;
            } else if red < 70 || white >= 20 {
                return None;
            }
        }
        Some(best)
    }
    pub(crate) fn timer(&self) -> Option<Timer> {
        let (mut left, mut right, mut top, mut bottom, mut n) = (440, 360, 490, 450, 0);
        for y in 452..487 {
            for x in 367..434 {
                let (r, g, b) = self.rgb(x, y);
                if (g >= 155 && g - r > 85 && g - b > 60 && b - r >= 25)
                    || (r >= 182 && r - b > 95 && r - g > 25)
                {
                    n += 1;
                    left = left.min(x);
                    right = right.max(x);
                    top = top.min(y);
                    bottom = bottom.max(y);
                }
            }
        }
        if !(30..=640).contains(&n)
            || !(19..=31).contains(&(bottom - top))
            || (left + right - 800i32).abs() > 10
        {
            return None;
        }
        Some(if right - left <= 23 {
            Timer::Single
        } else {
            Timer::Double
        })
    }
    // The green hand has a narrow upright finger above a wide palm. Don't
    // confuse it with the green timer, money, HP bar or floating lettering.
    pub(crate) fn hand(&self) -> Option<Point> {
        [
            (335..467, 190..350),
            (255..335, 190..350),
            (467..546, 190..350),
            (255..546, 90..190),
            (255..546, 350..392),
        ]
        .into_iter()
        .find_map(|(xs, ys)| self.hand_in(xs, ys))
    }
    fn hand_in(&self, xs: std::ops::Range<i32>, ys: std::ops::Range<i32>) -> Option<Point> {
        for y in ys.step_by(2) {
            for x in xs.clone().step_by(2) {
                if !green(self.rgb(x, y))
                    || !green(self.rgb(x, y + 7))
                    || !green(self.rgb(x, y + 15))
                    || green(self.rgb(x - 7, y))
                    || green(self.rgb(x + 7, y))
                {
                    continue;
                }
                let mut palm = 0;
                for j in y + 18..=y + 29 {
                    for i in x - 8..=x + 14 {
                        palm += i32::from(green(self.rgb(i, j)));
                    }
                }
                if palm >= 150 {
                    return Some((x + 3, y + 22));
                }
            }
        }
        None
    }
    fn disc(&self, x: i32, y: i32, timed: bool) -> Option<Point> {
        // Find the yellow center using perpendicular cross sections.
        let limit = |x: i32, y: i32, dx: i32, dy: i32| {
            (1..=46)
                .find(|d| !yellow(self.rgb(x + dx * d, y + dy * d)))
                .unwrap_or(47)
        };
        let a = limit(x, y, -1, 0);
        if a > 43 {
            return None;
        }
        let b = limit(x, y, 1, 0);
        if !(11..=44).contains(&(a + b)) {
            return None;
        }
        let x = x + (b - a) / 2;
        if !(47..753).contains(&x) {
            return None;
        }
        let a = limit(x, y, 0, -1);
        let b = limit(x, y, 0, 1);
        let h = a + b;
        if !(14..=44).contains(&h) {
            return None;
        }
        let y = y + (b - a) / 2;
        let a = limit(x, y, -1, 0);
        let b = limit(x, y, 1, 0);
        if (a + b - h).abs() > 7 {
            return None;
        }
        let x = x + (b - a) / 2;
        if !safe((x, y)) || !(44..756).contains(&x) || !(44..555).contains(&y) {
            return None;
        }
        const SPOKES: [Point; 12] = [
            (10, 0),
            (9, 5),
            (5, 9),
            (0, 10),
            (-5, 9),
            (-9, 5),
            (-10, 0),
            (-9, -5),
            (-5, -9),
            (0, -10),
            (5, -9),
            (9, -5),
        ];
        let radius = h / 4;
        let core = SPOKES
            .into_iter()
            .filter(|&(dx, dy)| yellow(self.rgb(x + dx * radius / 10, y + dy * radius / 10)))
            .count();
        if core < 10 {
            return None;
        }
        // During the countdown the button is active from its first yellow
        // frame. The separate animated white outline is irrelevant to the hit.
        if timed {
            let corner = (a + b).min(h) * 4 / 10;
            let square = [(-1, -1), (-1, 1), (1, -1), (1, 1)]
                .into_iter()
                .all(|(dx, dy)| yellow(self.rgb(x + dx * corner, y + dy * corner)));
            return (!square).then_some((x, y));
        }
        // Without a readable timer require more evidence before treating an
        // isolated yellow patch as a lifting game (startup or transition).
        let (_, _, blue) = self.rgb(x, y);
        let rim = SPOKES
            .into_iter()
            .filter(|&(dx, dy)| {
                (h / 2 + 2..=h / 2 + 9).any(|r| {
                    let (a, g, b) = self.rgb(x + dx * r / 10, y + dy * r / 10);
                    b > blue + 39 && b >= 105 && (a - g).abs() < 38 && (a - b).abs() < 78
                })
            })
            .count();
        (rim >= if h < 21 { 10 } else { 8 }).then_some((x, y))
    }
    fn target(&self, previous: Option<Point>, fading: Option<Point>, timed: bool) -> Option<Point> {
        let mut repeat = None;
        let (l, t, r, b) = (CENTER.x, CENTER.y, CENTER.x + CENTER.w, CENTER.y + CENTER.h);
        // Check a new center target before a retry. Wide frames still cover every
        // original seed exactly once, including those around the outside edges.
        let zones = [
            (l..r, t..b),
            (47..l, t..b),
            (r..754, t..b),
            (47..754, 47..t),
            (47..754, b..553),
        ];
        let count = if self.area == CROP { 1 } else { zones.len() };
        zones
            .into_iter()
            .take(count)
            .find_map(|(xs, ys)| self.scan_targets(xs, ys, previous, fading, &mut repeat, timed))
            .or(repeat)
    }
    fn scan_targets(
        &self,
        xs: std::ops::Range<i32>,
        ys: std::ops::Range<i32>,
        previous: Option<Point>,
        fading: Option<Point>,
        repeat: &mut Option<Point>,
        timed: bool,
    ) -> Option<Point> {
        let near = |(x, y): Point, (a, b): Point| (x - a).abs().max((y - b).abs()) < 9;
        // Coarse seeds, exact center. Reject flat patches before tracing edges.
        for y in ys.step_by(5) {
            for x in xs.clone().step_by(5) {
                if repeat.is_some_and(|(a, b)| (x - a).abs().max((y - b).abs()) < 20) {
                    continue;
                }
                let c = self.rgb(x, y);
                // Filter seeds by the brighter center. Both sides of a real
                // ring can be yellow too when it overlaps the gym wall.
                if (c.0 - c.1).abs() <= 14
                    && yellow(c)
                    && yellow(self.rgb(x + 5, y))
                    && yellow(self.rgb(x, y + 5))
                    && let Some(p) = self.disc(x, y, timed)
                {
                    if fading.is_some_and(|old| near(old, p)) {
                        continue;
                    }
                    if previous.is_some_and(|old| near(old, p)) {
                        *repeat = Some(p);
                        continue;
                    }
                    return Some(p);
                }
            }
        }
        None
    }
    pub(super) fn read(&self, active: bool) -> View {
        self.recognize(active, None, None)
    }
    pub(super) fn read_playing(&self, previous: Option<Point>, fading: Option<Point>) -> View {
        self.recognize(true, previous, fading)
    }
    fn recognize(&self, active: bool, previous: Option<Point>, fading: Option<Point>) -> View {
        debug_assert!(active || self.area == Area::CLIENT);
        let leave = self.leave();
        let menu = if leave { self.menu() } else { None };
        let timer = if leave && menu.is_none() {
            self.timer()
        } else {
            None
        };
        let playing = menu.is_none() && leave;
        let hand = if menu.is_none() && !active {
            self.hand()
        } else {
            None
        };
        let target = if playing && hand.is_none() {
            self.target(previous, fading, active || timer.is_some())
        } else {
            None
        };
        debug_assert!(safe(GET_UP));
        View {
            menu,
            cash: menu.and_then(|_| self.cash()),
            // Sample the blue HUD strip from this same bitmap, including the
            // cropped path. Mid-round target presses never have to wait on it.
            stamina: if active && timer == Some(Timer::Double) {
                None
            } else {
                crate::combat::stamina_from(|x, y| self.rgb(x, y))
            },
            hand,
            target,
            timer,
            leave,
        }
    }
}
