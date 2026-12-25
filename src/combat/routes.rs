//! Synthetic routes on a 50 ms grid. Sprint owns key presses and releases.
use super::{VK_A, VK_D, VK_W};

pub(super) struct Route {
    pub(super) side: u16,
    pub(super) hold: u64,
    pub(super) enter: u64,
    pub(super) switch: u64,
    pub(super) dash: (i32, u64),
    pub(super) jump: u64,
    pub(super) turns: [i32; 5],
}

// Early and late turns keep each pair distinct even when Sprint mirrors it.
const fn route(side: u16, sign: i32, ticks: u64, dash: bool) -> Route {
    let mut turns = [0; 5];
    turns[if sign < 0 { 1 } else { 3 }] = sign * 100;
    Route {
        side,
        hold: ticks * 50,
        enter: 0,
        switch: if ticks == 16 { 400 } else { 0 },
        dash: (0, if dash { 50 } else { 0 }),
        jump: if side == VK_W { 50 } else { 0 },
        turns,
    }
}

// Six short holds, four lateral dashes, two forward jumps and two long cuts.
pub(super) const ROUTES: &[Route] = &[
    route(VK_A, -1, 10, true),
    route(VK_D, 1, 10, true),
    route(VK_A, -1, 11, true),
    route(VK_D, 1, 11, true),
    route(VK_W, -1, 12, false),
    route(VK_W, 1, 12, false),
    route(VK_A, -1, 16, false),
    route(VK_D, 1, 16, false),
];
