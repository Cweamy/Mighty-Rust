use super::health::Meter;
use crate::{
    combat::{HEALTH_AREA, stamina_pixels},
    eat::vision::Frame,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Slot {
    Empty,
    Tool,
    Other,
    Misplaced,
    Inventory,
    #[default]
    Unreadable,
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct View {
    pub hp: Meter,
    pub hunger: Option<u8>,
    pub slot: Slot,
    pub equipped: Option<usize>,
}

// White text of "Solo / Durability / Training" on the two supplied tiles.
// The 48-pixel crop excludes the slot digit, the border and adjacent tools.
const TOOL: [u64; 29] = [
    0x0000101e0000,
    0x000010000000,
    0x000393820000,
    0x0004544c0000,
    0x000454500000,
    0x000454500000,
    0x0003938e0000,
    0,
    0,
    0,
    0x0025040000f0,
    0x000404000010,
    0x45a53ce28a10,
    0x002504028a10,
    0x28a544a28a10,
    0x002504128810,
    0x11253ca2f0f0,
    0x100000000000,
    0x0c0000000000,
    0,
    0x000040200f80,
    0x000000000200,
    0x058d4f276200,
    0x045141282200,
    0x045141282200,
    0x045141282200,
    0x079141292200,
    0x040000000000,
    0x038000000000,
];

fn tool(frame: &Frame, center: i32) -> bool {
    // Pack each row once. Require all three words to match the same offset.
    let rows: [u64; 35] = std::array::from_fn(|j| {
        let start = (j + 509) * 800 + (center - 27) as usize;
        frame.0[start..start + 54]
            .iter()
            .enumerate()
            .fold(0, |bits, (i, &px)| {
                let ink = (px >> 16 & 255) > 140 && (px >> 8 & 255) > 140 && (px & 255) > 140;
                bits | (u64::from(ink) << i)
            })
    });
    rows.windows(TOOL.len()).any(|window| {
        (0..7).any(|dx| {
            let mut diff = 0;
            for (i, (&row, &bits)) in window.iter().zip(TOOL.iter()).enumerate() {
                diff += ((row >> dx & 0xffff_ffff_ffff) ^ bits).count_ones();
                if diff > 30 || (i == 6 && diff > 11) || (i == 18 && diff > 23) {
                    return false;
                }
            }
            true
        })
    })
}

pub(super) fn hp_strip(pixels: &[u8]) -> Meter {
    let a = HEALTH_AREA;
    if pixels.len() != a.len() {
        return Meter::Hidden;
    }
    Meter::read(|x, y| {
        let i = (((y - a.y) * a.w + (x - a.x)) * 4) as usize;
        (
            i32::from(pixels[i + 2]),
            i32::from(pixels[i + 1]),
            i32::from(pixels[i]),
        )
    })
}

impl View {
    pub fn selected_for_stop(self) -> bool {
        self.slot == Slot::Tool
            && self.equipped == Some(0)
            && self.hunger.is_some()
            && self.hp != Meter::Red
            && self
                .hp
                .pixels()
                .is_none_or(|px| crate::combat::health_percent(px) > 0)
    }
    pub fn read(frame: &Frame) -> Self {
        let hp = Meter::read(|x, y| frame.rgb(x, y));
        let bar = frame.hotbar_view();
        let hunger = Frame::meter_from(|x, y| frame.rgb(x, y));
        let slot = if bar.inventory {
            Slot::Inventory
        } else if let Some(first) = bar.slots.first() {
            if !first.empty && tool(frame, first.center.0) {
                Slot::Tool
            } else if bar
                .slots
                .iter()
                .skip(1)
                .any(|s| !s.empty && !s.stack && tool(frame, s.center.0))
            {
                Slot::Misplaced
            } else if first.empty {
                Slot::Empty
            } else {
                Slot::Other
            }
        } else if hunger.is_some() && stamina_pixels(frame).is_some() && !frame.possible_hotbar() {
            // With no items at all, Roblox hides the whole bar.
            Slot::Empty
        } else {
            Slot::Unreadable
        };
        Self {
            hp,
            hunger,
            slot,
            equipped: bar.equipped(),
        }
    }
}
