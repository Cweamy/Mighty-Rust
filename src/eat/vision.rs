use super::first_slot;

pub const WIDTH: usize = 800;
pub const HEIGHT: usize = 599;
pub type Point = (i32, i32);
pub struct Frame(pub Vec<u32>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    pub center: Point,
    pub selected: bool,
    pub empty: bool,
    pub stack: bool,
}
impl Slot {
    // The closed hotbar removes empty keys and re-centres the remaining
    // tiles. Keep a gap in the key map without inventing a click position.
    const HIDDEN: Self = Self {
        center: (-1, -1),
        selected: false,
        empty: true,
        stack: false,
    };
}

// Thresholded eight-row number labels at 800x599, in 1–9, 0 key order.
// A selected tile changes a few antialiased pixels along the numerals.
const NUMBERS: [[u8; 8]; 10] = [
    [7, 6, 6, 6, 6, 6, 6, 6],
    [14, 31, 16, 24, 12, 12, 6, 63],
    [31, 24, 12, 28, 24, 16, 31, 14],
    [24, 8, 12, 22, 54, 127, 48, 48],
    [30, 6, 2, 30, 24, 48, 31, 30],
    [60, 30, 2, 31, 55, 50, 54, 28],
    [63, 59, 19, 24, 24, 12, 12, 4],
    [30, 54, 50, 30, 50, 35, 54, 30],
    [14, 27, 51, 51, 62, 48, 26, 14],
    [28, 62, 50, 35, 35, 50, 62, 28],
];
#[derive(Debug, Clone, Default)]
pub struct View {
    pub percent: u8,
    pub slots: Vec<Slot>,
    pub inventory: bool,
    pub stacks: Vec<Point>,
}

impl View {
    // Mask every property, including selection and empty drag targets.
    // Preserve the actual hotkeys even on a compacted bar.
    pub(crate) fn reserve(&mut self, count: usize) {
        for (key, slot) in self.slots.iter_mut().take(count).enumerate() {
            // The non-stack SP style can be put back after food, never filled.
            if count == 2 && key == 0 && !slot.empty && !slot.stack {
                continue;
            }
            *slot = Slot::HIDDEN;
        }
    }
    pub fn equipped(&self) -> Option<usize> {
        self.slots.iter().position(|s| s.selected)
    }
    pub fn food(&self, mode: usize) -> Option<usize> {
        (first_slot(mode)..self.slots.len()).find(|&i| self.slots[i].stack)
    }
    pub fn destination(&self, mode: usize) -> Option<usize> {
        (first_slot(mode)..self.slots.len())
            .find(|&i| self.slots[i].empty && self.slots[i] != Slot::HIDDEN)
    }
}

impl Frame {
    pub(crate) fn from_bgra(bytes: &[u8]) -> Self {
        debug_assert_eq!(bytes.len(), WIDTH * HEIGHT * 4);
        Self(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(u32::from_le_bytes)
                .collect(),
        )
    }
    pub(crate) fn rgb(&self, x: i32, y: i32) -> (i32, i32, i32) {
        let px = self.0[y as usize * WIDTH + x as usize];
        (
            (px >> 16 & 255) as i32,
            (px >> 8 & 255) as i32,
            (px & 255) as i32,
        )
    }
    fn count(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        test: impl Fn((i32, i32, i32)) -> bool,
    ) -> usize {
        (y..y + h)
            .map(|j| (x..x + w).filter(|&i| test(self.rgb(i, j))).count())
            .sum()
    }
    // The orange fill and unfilled gray track sit between two black outlines.
    fn meter(&self) -> Option<u8> {
        Self::meter_from(|x, y| self.rgb(x, y))
    }
    // Lifting samples the same meter directly from its reusable BGRA surface.
    pub(crate) fn meter_from(rgb: impl Fn(i32, i32) -> (i32, i32, i32)) -> Option<u8> {
        let black = |(r, g, b): (i32, i32, i32)| r.max(g).max(b) < 26;
        let outline = |y| (18..124).filter(|&x| black(rgb(x, y))).count();
        if outline(130) < 91 || outline(141) < 88 {
            return None;
        }
        let mut samples = [0; 3];
        for (i, y) in [135, 136, 137].into_iter().enumerate() {
            let mut end = 10;
            let mut invalid = 0;
            for x in 10..135 {
                let (r, g, b) = rgb(x, y);
                if r >= 175 && g >= 105 && r > b + 80 && g > b + 40 {
                    if x - end > 3 {
                        return None;
                    }
                    end = x + 1;
                } else if !(45..=84).contains(&r) || (r - g).abs() + (g - b).abs() > 8 {
                    invalid += 1;
                }
            }
            if invalid > 6 {
                return None;
            }
            samples[i] = ((end - 10) * 100 + 62) / 125;
        }
        samples.sort();
        if samples[2] - samples[0] > 3 {
            return None;
        }
        Some(samples[1] as u8)
    }
    fn gray((r, g, b): (i32, i32, i32)) -> bool {
        (32..=46).contains(&r) && (r - g).abs() + (g - b).abs() <= 6
    }
    fn yellow((r, g, b): (i32, i32, i32)) -> bool {
        (57..=110).contains(&r) && g > b + 18 && r > g + 7 && b < 43
    }
    fn digit((r, g, b): (i32, i32, i32)) -> bool {
        r.min(g).min(b) > 145
    }
    fn gold((r, g, b): (i32, i32, i32)) -> bool {
        r > 140 && g > 85 && r > b + 50 && r > g + 12
    }
    pub(super) fn slot_key(&self, c: i32) -> Option<usize> {
        let mut ink = [0u16; 12];
        let mut columns = 0u16;
        for (y, row) in ink.iter_mut().enumerate() {
            for x in 0..12 {
                if Self::digit(self.rgb(c - 30 + x, 499 + y as i32)) {
                    *row |= 1 << x;
                }
            }
            columns |= *row;
        }
        let top = ink.iter().position(|&r| r != 0)?;
        let left = columns.trailing_zeros();
        if top + 8 > ink.len() || columns >> left > 255 {
            return None;
        }
        let label = u64::from_le_bytes(std::array::from_fn(|j| (ink[top + j] >> left) as u8));
        // The closest pair differs by eleven bits, so these matches are unique.
        NUMBERS
            .iter()
            .position(|&n| (u64::from_le_bytes(n) ^ label).count_ones() <= 4)
    }
    fn slot(&self, c: i32) -> Option<Slot> {
        if self.count(c - 30, 499, 12, 12, Self::digit) < 6 {
            return None;
        }
        // Three-line item names overlap the usual strip. Confirm the same
        // background beside the number before accepting a partially covered row.
        let background = |test: fn((i32, i32, i32)) -> bool| {
            let hits = self.count(c - 21, 510, 43, 6, test);
            hits >= 200 || (hits >= 125 && self.count(c - 16, 501, 37, 7, test) >= 240)
        };
        let selected = background(Self::yellow);
        if !selected && !background(Self::gray) {
            return None;
        }
        let stack = self.count(c - 15, 533, 31, 19, Self::gold) >= 8;
        let empty = !selected
            && !stack
            && self.count(c - 28, 515, 56, 21, Self::gray) > 1150
            && self.count(c - 28, 515, 56, 21, Self::digit) == 0;
        Some(Slot {
            center: (c, 525),
            selected,
            stack,
            empty,
        })
    }
    // A broken digit or a covered slot can defeat the precise bar parser.
    // Do not spend money on evidence of an empty bar when a tile remains.
    fn possible_tile(&self, c: i32) -> bool {
        self.count(c - 22, 544, 45, 7, |p| Self::gray(p) || Self::yellow(p)) > 240
            && (self.count(c - 30, 499, 12, 12, Self::digit) >= 3
                || self.count(c - 23, 513, 46, 22, Self::digit) >= 5)
    }
    pub(crate) fn possible_hotbar(&self) -> bool {
        (0..19).any(|i| self.possible_tile((399.5 + (i - 9) as f64 * 34.6).round() as i32))
    }
    fn hotbar(&self) -> Vec<Slot> {
        // The collapsed hotbar is centered again whenever its length changes.
        for n in (1..=10).rev() {
            let mut slots = Vec::new();
            for i in 0..n {
                let center = (399.5 + (2 * i + 1 - n) as f64 * 34.6).round() as i32;
                if let Some(s) = self.slot(center) {
                    slots.push(s);
                } else {
                    break;
                }
            }
            if slots.len() == n as usize {
                return slots;
            }
        }
        Vec::new()
    }

    // Thresholded, tightly cropped gold text from the supplied inventory.
    // Comparing the glyphs avoids treating x10 and other stacks as x12.
    fn stack_at(&self, c: i32, y: i32) -> Option<u8> {
        const X12: [u32; 6] = [0xe60, 0x184a, 0x84e, 0xc44, 0x64e, 0x1e4b];
        const X8: [u32; 8] = [0xf00, 0x980, 0x19b2, 0xf9e, 0x198c, 0x188c, 0x199e, 0xf33];
        let mut bitmap = [0u32; 15];
        let mut start = 15;
        let mut shift = 24;
        for (j, row) in bitmap.iter_mut().enumerate() {
            for k in 0..24 {
                if Self::gold(self.rgb(c - 12 + k, y + 11 + j as i32)) {
                    *row |= 1 << k;
                    start = start.min(j);
                    shift = shift.min(k);
                }
            }
        }
        if start == 15 {
            return None;
        }
        // A six can differ from an eight by just the upper-right stroke.
        // Require the entire quantity for single-digit refills, including
        // the final row. The hotbar itself may contain partially eaten food.
        for row in &mut bitmap {
            *row >>= shift;
        }
        let ink = &bitmap[start..];
        if ink.starts_with(&X8) && ink[X8.len()..].iter().all(|&row| row == 0) {
            return Some(8);
        }
        if ink.len() < X12.len() {
            return None;
        }
        let diff = ink
            .iter()
            .enumerate()
            .map(|(j, row)| (*row ^ X12.get(j).copied().unwrap_or(0)).count_ones())
            .sum::<u32>();
        (diff <= 6).then_some(12)
    }
    pub fn hotbar_view(&self) -> View {
        let mut slots = self.hotbar();
        let inventory = slots.len() == 10 && self.count(87, 171, 40, 9, Self::gray) > 320;
        if !slots.is_empty() && slots.len() < 10 {
            // A partially obscured ten-tile bar can resemble a shorter bar.
            // Don't interpret the obscured first tile as a free tool slot.
            if self.possible_tile(slots[0].center.0 - 69)
                || self.possible_tile(slots[slots.len() - 1].center.0 + 69)
            {
                return View::default();
            }
            let mut keyed = Vec::with_capacity(10);
            for tile in slots {
                let Some(key) = self.slot_key(tile.center.0) else {
                    return View::default();
                };
                if key < keyed.len() {
                    return View::default();
                }
                keyed.resize(key, Slot::HIDDEN);
                keyed.push(tile);
            }
            slots = keyed;
        }
        View {
            slots,
            inventory,
            ..Default::default()
        }
    }
    // After cursor aim recheck only the source and numbered destination.
    pub(super) fn refill_valid(
        &self,
        mode: usize,
        protected: bool,
        key: usize,
        from: Point,
        to: Point,
    ) -> bool {
        let mut v = self.hotbar_view();
        if !v.inventory {
            return false;
        }
        if protected {
            v.reserve(super::food_start(mode, true));
        }
        v.destination(mode)
            .is_some_and(|i| i == key && v.slots[i].center == to && self.slot_key(to.0) == Some(i))
            && self.stack_at(from.0, from.1).is_some()
    }
    pub fn read(&self) -> Option<View> {
        let percent = self.meter()?;
        let View {
            slots, inventory, ..
        } = self.hotbar_view();
        let mut stacks = Vec::new();
        let mut smaller = Vec::new();
        if inventory {
            for row in 0..5 {
                for col in 0..10 {
                    let x = (108.5 + 65.5 * col as f64).round() as i32;
                    let y = 190 + 62 * row;
                    if self.count(x - 19, y - 18, 38, 8, Self::gray) > 268 {
                        match self.stack_at(x, y) {
                            Some(12) => stacks.push((x, y)),
                            Some(8) => smaller.push((x, y)),
                            _ => {}
                        }
                    }
                }
            }
        }
        stacks.extend(smaller);
        Some(View {
            percent,
            slots,
            inventory,
            stacks,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refill_rejects_six_and_incomplete_eight() {
        // x6 from the supplied Chicken Fries tile and the inventory x8.
        let six = [0xf00, 0xb80, 0x99, 0xfcf, 0x19ce, 0x18ce, 0xd9b, 0x719];
        let eight = [0xf00, 0x980, 0x19b2, 0xf9e, 0x198c, 0x188c, 0x199e, 0xf33];
        let mut ambiguous = eight;
        ambiguous[2] &= !0x1800;
        for (rows, expected) in [(six, None), (ambiguous, None), (eight, Some(8))] {
            let mut f = Frame(vec![0; WIDTH * HEIGHT]);
            for (j, row) in rows.iter().enumerate() {
                for x in 0..13 {
                    if row & (1 << x) != 0 {
                        f.0[(205 + j) * WIDTH + 430 + x] = 0xf8ad14;
                    }
                }
            }
            assert_eq!(f.stack_at(436, 190), expected);
        }
    }

    fn sparse(keys: &[usize]) -> Frame {
        let mut f = Frame(vec![0; WIDTH * HEIGHT]);
        for (i, &key) in keys.iter().enumerate() {
            let c = (399.5 + (2.0 * i as f64 + 1.0 - keys.len() as f64) * 34.6).round() as usize;
            for y in 494..556 {
                f.0[y * WIDTH + c - 31..y * WIDTH + c + 32].fill(0x473717);
            }
            for (y, bits) in NUMBERS[key].iter().enumerate() {
                for x in 0..8 {
                    if bits & (1 << x) != 0 {
                        f.0[(502 + y) * WIDTH + c - 26 + x] = 0xffffff;
                    }
                }
            }
            f.0[541 * WIDTH + c - 5..541 * WIDTH + c + 5].fill(0xf8ad14);
        }
        f
    }

    #[test]
    fn protected_sparse_bar_keeps_real_keys() {
        let mut v = sparse(&[0, 3, 4, 5]).hotbar_view();
        assert_eq!(v.food(2), Some(0));
        v.reserve(1);
        assert_eq!(v.food(2), Some(3));
        assert_eq!(v.destination(2), None);
        assert!(!v.slots[0].selected);
        assert_eq!(v.slots[3].center, (365, 525));
    }

    #[test]
    fn lone_food_has_its_own_number_even_at_the_center() {
        for key in 0..10 {
            let v = sparse(&[key]).hotbar_view();
            assert_eq!(v.equipped(), Some(key));
            assert_eq!(v.food(0), (key >= 1).then_some(key));
            assert_eq!(v.food(1), (key >= 2).then_some(key));
            assert_eq!(v.destination(2), None);
            assert!(!v.inventory);
            assert_eq!(v.slots[key].center, (400, 525));
        }
    }

    #[test]
    fn ambiguous_keys_do_not_create_fake_inventory_destinations() {
        for keys in [[2, 2], [4, 1]] {
            let f = sparse(&keys);
            assert!(f.hotbar_view().slots.is_empty());
            assert!(f.possible_hotbar());
        }
        let mut f = sparse(&[1]);
        for y in 502..510 {
            f.0[y * WIDTH + 374..y * WIDTH + 381].fill(0xffffff);
        }
        assert!(f.hotbar_view().slots.is_empty());
        assert!(f.possible_hotbar());
    }

    #[test]
    #[ignore = "Local in-game frame with Kung Fu on 1 and a taco on 3"]
    fn replay_solo_hotbar_gap() {
        let img = image::open("target/fatlive.png").unwrap().into_rgb8();
        let frame = Frame(
            img.pixels()
                .map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]]))
                .collect(),
        );
        let view = frame.hotbar_view();
        assert_eq!(view.slots.len(), 3);
        assert!(!view.slots[0].empty);
        assert_eq!(view.slots[1], Slot::HIDDEN);
        assert_eq!(view.food(1), Some(2));
        assert_eq!(view.destination(0), None);
        assert_eq!(view.equipped(), None);
    }

    #[test]
    fn selected_background() {
        assert!(Frame::yellow((71, 55, 23)));
        assert!(!Frame::yellow((36, 36, 36)));
    }
    #[test]
    #[ignore = "needs the user's local screenshot fixtures"]
    fn screenshots() {
        for id in ["ea5be", "1a789", "e4ea6"] {
            let bytes = std::fs::read(format!("target/{id}.rgb")).unwrap();
            let mut data: Vec<u32> = bytes
                .as_chunks::<3>()
                .0
                .iter()
                .map(|b| u32::from_be_bytes([0, b[0], b[1], b[2]]))
                .collect();
            data.resize(WIDTH * HEIGHT, 0);
            let frame = Frame(data);
            let view = frame.read().expect(id);
            println!("{id}: {view:?}");
            assert!((35..=39).contains(&view.percent));
            if id == "ea5be" {
                assert_eq!(view.destination(0), Some(1));
                assert_eq!(view.destination(1), Some(2));
                assert_eq!(view.stacks.len(), 8);
                assert!(view.stacks.iter().all(|(x, _)| *x < 490));
                let target = view.slots[1].center;
                assert!(frame.refill_valid(0, false, 1, (436, 190), target));
                let mut changed = Frame(frame.0.clone());
                for y in 201..216 {
                    changed.0[y * WIDTH + 424..y * WIDTH + 448].fill(0x242424);
                }
                assert!(!changed.refill_valid(0, false, 1, (436, 190), target));
                // Project the supplied x12 label onto the second empty hotbar cell.
                let mut moved = frame;
                for y in 0..11 {
                    for x in 0..24 {
                        moved.0[(538 + y) * WIDTH + 145 + x] = moved.0[(203 + y) * WIDTH + 358 + x];
                    }
                }
                let after = moved.read().unwrap();
                assert_eq!(after.food(0), Some(1));
                assert_eq!(after.food(1), None);
                assert_eq!(after.destination(0), Some(2));
            } else if id == "1a789" {
                assert_eq!(view.slots.len(), 1);
            }
        }
    }
}
