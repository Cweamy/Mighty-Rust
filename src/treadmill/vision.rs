//! Recognition for the two treadmill menus and the moving WASD tile.
//! All coordinates are relative to the 800 × 599 game client.
use super::{Cash, Point, Timer};
use crate::{lift::vision::Screen, recording::capture::Area};

pub(super) const STRIP: Area = Area {
    x: 144,
    y: 140,
    w: 512,
    h: 176,
};
pub(super) fn in_lane((x, y): Point) -> bool {
    STRIP.contains(x - 26, y - 16) && STRIP.contains(x + 16, y + 16)
}
const ROW_OFFSETS: [i32; 5] = [208, 177, 147, 116, 85];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Focus,
    Levels(u8),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Menu {
    pub page: Page,
    pub y: i32, // center of Leave, the common anchor on both menus
}
impl Menu {
    pub fn focus(self, mode: usize) -> Point {
        (if mode == 5 { 334 } else { 466 }, self.y - 33)
    }
    pub fn level(self, n: u8) -> Point {
        // Keep the mouse halo away from the numbered label.
        (450, self.y - ROW_OFFSETS[usize::from(n - 1)])
    }
    pub fn leave(self) -> Point {
        (400, self.y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Prompt {
    pub key: u8,
    pub center: Point,
}
impl Prompt {
    pub fn same_tile(self, other: Self) -> bool {
        self.key == other.key
            && self.center.0.abs_diff(other.center.0) <= 9
            && self.center.1.abs_diff(other.center.1) <= 9
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct View {
    pub menu: Option<Menu>,
    pub leave: bool,
    pub cash: Option<Cash>,
    pub hand: Option<Point>,
    pub key: Option<Prompt>,
    pub timer: Option<Timer>,
    pub stamina: Option<u8>,
    pub hunger: Option<u8>,
}
impl View {
    pub fn full(self) -> bool {
        self.stamina == Some(crate::combat::STAMINA_AREA.w as u8)
    }
    pub fn on_floor(self) -> bool {
        !self.leave
            && self.menu.is_none()
            && self.hand.is_none()
            && self.key.is_none()
            && self.timer.is_none()
            && self.hunger.is_some()
    }
}
fn leave_y(s: &Screen<'_>) -> Option<i32> {
    let red = |x, y| {
        let (r, g, b) = s.rgb(x, y);
        (r - 149).abs() <= 13 && (g - 73).abs() <= 13 && (b - 73).abs() <= 13
    };
    let stripe = |y| red(378, y) && red(422, y) && red(374, y) && red(426, y);
    // The focus menu is short. Its Leave button sits much higher than
    // the one on the five-level panel, so find it instead of guessing Y.
    let mut first = 0;
    let mut height = 0;
    for y in 214..491 {
        if stripe(y) {
            if height == 0 {
                first = y;
            }
            height += 1;
        } else {
            if (8..=14).contains(&height) {
                let mid = first + height / 2;
                let ink = (mid - 4..=mid + 4)
                    .flat_map(|j| (386..=414).map(move |x| (x, j)))
                    .filter(|&(x, j)| white(s.rgb(x, j)))
                    .count();
                if ink >= 10 {
                    return Some(mid);
                }
            }
            height = 0;
        }
    }
    None
}
fn white((r, g, b): (i32, i32, i32)) -> bool {
    r.min(g).min(b) >= 144 && r.max(g).max(b) - r.min(g).min(b) < 34
}
fn grey((r, g, b): (i32, i32, i32)) -> bool {
    (64..=145).contains(&r) && r.max(g).max(b) - r.min(g).min(b) < 12
}
fn menu_at(s: &Screen<'_>, anchor: i32) -> Option<Menu> {
    let y = anchor - 33;
    let grey_count = |xs: &[i32], center: i32| {
        (center - 4..=center + 4)
            .map(|row| xs.iter().filter(|&&x| grey(s.rgb(x, row))).count())
            .sum::<usize>()
    };
    // Roblox brightens a hovered button. Test both wings of each button
    // independently so the cursor can cover part of one without hiding it.
    let wing = |xs: &[i32]| {
        (y - 4..=y + 4)
            .map(|row| {
                xs.iter()
                    .filter(|&&x| {
                        let (r, g, b) = s.rgb(x, row);
                        (46..=184).contains(&r) && r.max(g).max(b) - r.min(g).min(b) < 15
                    })
                    .count()
            })
            .sum::<usize>()
    };
    let left = wing(&[281, 287, 293, 299, 370, 376, 382, 388]);
    let right = wing(&[409, 412, 414, 416, 514, 517, 519, 522]);
    if left.min(right) >= 29 && left.max(right) >= 52 {
        let text = |x: i32, w: i32| {
            (y - 5..=y + 5)
                .flat_map(|row| (x - w..=x + w).map(move |col| (col, row)))
                .filter(|&(col, row)| white(s.rgb(col, row)))
                .count()
        };
        let stamina = text(334, 30);
        let speed = text(466, 48);
        if (stamina >= 58 && speed >= 70) || (stamina >= 42 && speed >= 102) {
            return Some(Menu {
                page: Page::Focus,
                y: anchor,
            });
        }
    }
    if anchor < 355 {
        return None;
    }
    let mut best = 0u8;
    for (index, offset) in ROW_OFFSETS.into_iter().enumerate() {
        let y = anchor - offset;
        if grey_count(&[329, 348, 380, 388, 412, 420, 460, 471], y) < 56 {
            return None;
        }
        let (mut lit, mut locked) = (0, 0);
        for row in y - 6..=y + 6 {
            for x in 392..=408 {
                let c @ (r, g, b) = s.rgb(x, row);
                lit += u32::from(white(c));
                locked += u32::from(r >= 134 && r - g >= 60 && r - b >= 60);
            }
        }
        // All five digits have to agree on an unlocked prefix. An obscured
        // number is never evidence that a lower level should be purchased.
        if (7..=42).contains(&lit) && locked <= 2 && best as usize == index {
            best += 1;
        } else if !(7..=42).contains(&locked) || lit > 2 {
            return None;
        }
    }
    Some(Menu {
        page: Page::Levels(best),
        y: anchor,
    })
}

// Thresholded 21 × 13 glyphs measured from the supplied game crops. Each
// row packs white letter pixels into a word, with the left edge in bit 0.
const LETTERS: [(u8, [u32; 13]); 4] = [
    (
        b'W',
        [
            0x80402, 0xc0e06, 0x40e04, 0x40a04, 0x61b0c, 0x21108, 0x21108, 0x33198, 0x12090,
            0x16090, 0x1e0f0, 0x0c060, 0x0c060,
        ],
    ),
    (
        b'A',
        [
            0x00600, 0x00700, 0x00d00, 0x00980, 0x01880, 0x010c0, 0x03040, 0x03040, 0x03fe0,
            0x06020, 0x04030, 0x0c010, 0x08018,
        ],
    ),
    (
        b'S',
        [
            0x01f80, 0x030c0, 0x00060, 0x00060, 0x00060, 0x001c0, 0x00f00, 0x03800, 0x06000,
            0x06000, 0x06000, 0x030e0, 0x01f80,
        ],
    ),
    (
        b'D',
        [
            0x01ff0, 0x03830, 0x06030, 0x0c030, 0x08030, 0x18030, 0x18030, 0x18030, 0x08030,
            0x0c030, 0x06030, 0x03830, 0x01ff0,
        ],
    ),
];

#[inline]
fn bright(bytes: &[u8], i: usize) -> bool {
    let b = bytes[i];
    if b < 120 {
        return false;
    }
    let (g, r) = (bytes[i + 1], bytes[i + 2]);
    let min = r.min(g).min(b);
    min >= 120 && r.max(g).max(b) - min < 42
}
fn dark_tile(bytes: &[u8], center: usize, stride: usize) -> bool {
    let dx = 16 * 4;
    let dy = 16 * stride;
    let points = [
        center - dy - dx,
        center - dy,
        center - dy + dx,
        center - dx,
        center + dx,
        center + dy - dx,
        center + dy,
        center + dy + dx,
    ];
    points
        .into_iter()
        .filter(|&i| {
            let (b, g, r) = (bytes[i], bytes[i + 1], bytes[i + 2]);
            let hi = r.max(g).max(b);
            (22..=86).contains(&hi) && hi - r.min(g).min(b) <= 43
        })
        .count()
        >= 7
}

fn scan(bytes: &[u8], area: Area, range: Area, last: Option<Prompt>) -> Option<Prompt> {
    debug_assert_eq!(bytes.len(), area.len());
    let stride = area.w as usize * 4;
    let mut previous = None;
    for y in range.y + 16..range.y + range.h - 16 {
        let row = (y - area.y - 6) as usize * stride;
        for x in range.x + 16..range.x + range.w - 16 {
            let seed = row + ((x - area.x) as usize) * 4;
            if !bright(bytes, seed) || bright(bytes, seed - 4) || bright(bytes, seed - stride) {
                continue;
            }
            for (key, rows) in &LETTERS {
                let cx = x + 10 - rows[0].trailing_zeros() as i32;
                if cx + 16 >= area.x + area.w {
                    continue;
                }
                let center = row + 6 * stride + (cx - area.x) as usize * 4;
                if !dark_tile(bytes, center, stride) {
                    continue;
                }
                let mut error = 0;
                let limit = if *key == b'W' { 21 } else { 14 };
                for (j, expected) in rows.iter().enumerate() {
                    let start = center - 6 * stride - 40 + j * stride;
                    let mut actual = 0u32;
                    for k in 0..21 {
                        actual |= u32::from(bright(bytes, start + 4 * k)) << k;
                    }
                    error += (actual ^ expected).count_ones();
                    if error > limit {
                        break;
                    }
                }
                if error <= limit {
                    let found = Prompt {
                        key: *key,
                        center: (cx, y),
                    };
                    if last.is_some_and(|p| p.same_tile(found)) {
                        previous = Some(found);
                    } else {
                        return Some(found);
                    }
                }
            }
        }
    }
    previous
}
pub(super) fn prompt(bytes: &[u8], area: Area, last: Option<Prompt>) -> Option<Prompt> {
    debug_assert!(area == STRIP || area == Area::CLIENT);
    scan(bytes, area, STRIP, last).or_else(|| {
        (area == Area::CLIENT)
            .then(|| {
                scan(
                    bytes,
                    area,
                    Area {
                        x: 56,
                        y: 90,
                        w: 688,
                        h: 376,
                    },
                    last,
                )
            })
            .flatten()
    })
}
#[cfg(test)]
pub(super) fn read(bytes: &[u8], last: Option<Prompt>) -> View {
    read_frame(bytes, last, true)
}
pub(super) fn read_frame(bytes: &[u8], last: Option<Prompt>, check_stamina: bool) -> View {
    let screen = Screen::full(bytes);
    let leave = leave_y(&screen);
    let menu = leave.and_then(|y| menu_at(&screen, y));
    let hand = if menu.is_none() { screen.hand() } else { None };
    let key = if menu.is_none() && hand.is_none() {
        prompt(bytes, Area::CLIENT, last)
    } else {
        None
    };
    View {
        menu,
        hand,
        key,
        leave: leave.is_some(),
        cash: screen.cash(),
        timer: if leave.is_some() && menu.is_none() && hand.is_none() {
            screen.timer()
        } else {
            None
        },
        stamina: if check_stamina {
            crate::combat::stamina_from(|x, y| screen.rgb(x, y))
        } else {
            None
        },
        hunger: screen.hunger(),
    }
}
