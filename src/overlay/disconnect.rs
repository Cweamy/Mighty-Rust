use super::Overlay;
use crate::eat::{vision::Frame, windows::capture};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Monitor(Option<Instant>);

impl Monitor {
    pub(super) fn detected(&mut self, ui: &Overlay) -> bool {
        if !ui.accepts_stop() || ui.picking.is_some() {
            self.0 = None;
            return false;
        }
        if self
            .0
            .is_some_and(|last| last.elapsed() < Duration::from_millis(300))
        {
            return false;
        }
        self.0 = Some(Instant::now());
        let frame = if ui.strike.testing() {
            crate::eat::windows::visible_hud(ui.game).or_else(|| capture(ui.game))
        } else {
            capture(ui.game)
        };
        frame.is_some_and(|frame| visible(&frame))
    }
}

impl Overlay {
    pub(super) fn stop_disconnected(&mut self) {
        const WHY: &str = "Roblox disconnected";
        self.eat.interrupt();
        self.combat.suspend();
        if self.strike.testing() {
            self.strike.stop(WHY);
        }
        if self.speed.running() {
            self.speed.stop(WHY);
        }
        // Manual cancellation can send a tool click. Never send it over a dialog.
        if self.solo.running() {
            self.solo.stop(WHY);
        }
        if self.lift.mode().is_some() {
            self.lift.stop(WHY);
        }
        if self.treadmill.mode().is_some() {
            self.treadmill.stop(WHY);
        }
        self.disconnected = true;
    }
}

// The centered modal moves vertically with the error message length.
// Match the divider and the English heading independently of the error code.
fn visible(frame: &Frame) -> bool {
    let light = |x, y| {
        let (r, g, b) = frame.rgb(x, y);
        r.min(g).min(b) > 150
    };
    (125..=265).any(|y| {
        if ![225, 300, 400, 500, 574]
            .iter()
            .all(|&x| light(x, y) && !light(x, y - 2) && !light(x, y + 2))
        {
            return false;
        }
        // One bit per 2x2 block of the 120x16 "Disconnected" title.
        let rows: [u64; 8] = [
            0x40000000000018e,
            0x400c0000000001e,
            0x79dfce3df339db2,
            0x4b6c696db48c7b2,
            0x4fec6f6d3cccdb2,
            0x4c6c616d34cd1b2,
            0x79ddef6d37bdf9e,
            0x519886012310c8e,
        ];
        (-1..=1).any(|dx| {
            (-1..=1).any(|dy| {
                let mut errors = 0;
                for (j, expected) in rows.iter().enumerate() {
                    let top = y - 33 + dy + 2 * j as i32;
                    let mut bits = 0u64;
                    for i in 0..60 {
                        let left = 340 + dx + 2 * i;
                        if (0..4).filter(|k| light(left + k % 2, top + k / 2)).count() >= 2 {
                            bits |= 1 << i;
                        }
                    }
                    errors += (bits ^ expected).count_ones();
                    if errors > 48 {
                        return false;
                    }
                }
                true
            })
        })
    })
}

#[test]
fn divider_alone_is_not_a_disconnect() {
    let mut frame = Frame(vec![0x393b3d; 800 * 599]);
    frame.0[225 * 800 + 220..225 * 800 + 580].fill(0xffffff);
    assert!(!visible(&frame));
}

#[test]
#[ignore = "local Roblox error 277 screenshot"]
fn error_277() {
    let img = image::open("target/disconnected.png").unwrap().into_rgb8();
    let mut frame = Frame(
        (0..800 * 599)
            .map(|i| {
                let [r, g, b] = img.get_pixel(1 + i % 800, 31 + i / 800).0;
                u32::from_be_bytes([0, r, g, b])
            })
            .collect(),
    );
    assert!(visible(&frame));
    frame.0.rotate_left(40 * 800);
    assert!(visible(&frame));
    frame.0[152 * 800..168 * 800].fill(0x393b3d);
    assert!(!visible(&frame));
}
