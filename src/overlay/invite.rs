// Event invitation in the 800 x 599 Roblox client. Never click on color alone.
use crate::eat::{
    vision::Frame,
    windows::{Pending, capture, ready},
};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    UI::WindowsAndMessaging::GetForegroundWindow,
};
const DECLINE: (i32, i32) = (422, 140);
pub(super) fn visible(f: &Frame) -> bool {
    matches_prompt(f, false)
}
// Only tolerate a covered label after the full Decline text was verified.
// The adjacent Accept button, timer and event caption must still match.
fn matches_prompt(f: &Frame, aiming: bool) -> bool {
    let light = |x, y| {
        let (r, g, b) = f.rgb(x, y);
        r.min(g).min(b)
    };
    if ![325, 326, 473, 474]
        .iter()
        .all(|&x| [115, 129, 146, 162].iter().all(|&y| light(x, y) > 205))
    {
        return false;
    }
    let mut red_samples = 0;
    for y in [134, 145] {
        for x in [366, 377, 388] {
            let (r, g, b) = f.rgb(x, y);
            let (red, green, blue) = f.rgb(x + 44, y);
            if red >= 80 && red - green >= 55 && red - blue >= 55 {
                red_samples += 1;
            }
            if g < 56 || g - r < 22 || g - b < 36 {
                return false;
            }
        }
    }
    let matches = |x, y, rows: &[u32]| {
        let diff: u32 = rows
            .iter()
            .enumerate()
            .map(|(j, row)| {
                let mask = (0..28).fold(0u32, |bits, i| {
                    bits | ((light(x + i, y + j as i32) > 90) as u32) << i
                });
                (mask ^ row).count_ones()
            })
            .sum();
        diff <= 12
    };
    // The event name and remaining seconds can change.
    red_samples >= 4
        && (aiming || matches(407, 138, &[0x1a8b6e0, 0xb88ea0, 0x388aa0, 0x1a9b6e0]))
        && matches(363, 139, &[0x1bb6640, 0x2b12c0, 0x3912e0, 0xb6e20])
        && matches(
            369,
            156,
            &[
                0x4100040, 0x410001e, 0xfd19f48, 0x5d1d548, 0x4505548, 0x5d19548,
            ],
        )
        && matches(389, 122, &[0xd0000, 0x9768c, 0x9572e, 0x15162, 0x5564c])
}

#[derive(Default)]
pub(super) struct Invite {
    next: Option<Instant>,
    click: Option<Pending>,
    verify: bool,
    attempts: u8,
}
impl Invite {
    // Return true while the cursor is reserved for this click.
    pub(super) fn tick(&mut self, game: HWND, active: bool) -> bool {
        if !active || unsafe { GetForegroundWindow() != game } {
            *self = Self::default();
            return false;
        }
        let now = Instant::now();
        if let Some(click) = &mut self.click {
            if click.aiming_at_button() {
                let mut p = POINT {
                    x: DECLINE.0,
                    y: DECLINE.1,
                };
                if unsafe { crate::ClientToScreen(game, &mut p) } == 0
                    || !click.aimed_at(p)
                    || !capture(game).is_some_and(|f| matches_prompt(&f, true))
                {
                    self.click = None;
                    return false;
                }
            }
            if let Some(sent) = click.poll(game) {
                self.click = None;
                self.verify = sent;
                self.next = Some(Instant::now() + Duration::from_millis(180));
            }
            return true;
        }
        if self.next.is_some_and(|t| now < t) {
            return self.verify;
        }
        let verify = std::mem::take(&mut self.verify);
        if !ready(game) {
            return false;
        }
        self.next = Some(now + Duration::from_millis(400));
        let Some(frame) = capture(game) else {
            return false;
        };
        if !verify {
            self.attempts = 0;
        }
        if (if verify {
            matches_prompt(&frame, true)
        } else {
            visible(&frame)
        }) && self.attempts < 2
        {
            self.click = Pending::button(game, DECLINE);
            self.attempts += 1;
        }
        self.click.is_some()
    }
}
#[test]
#[ignore = "local event screenshot"]
fn poison_event() {
    let img = image::open("target/poison.png").unwrap().into_rgb8();
    let mut f = Frame(vec![0; 800 * 599]);
    for y in 0..599 {
        for x in 0..800 {
            let [r, g, b] = img.get_pixel(x + 1, y + 31).0;
            f.0[(y * 800 + x) as usize] = u32::from_be_bytes([0, r, g, b]);
        }
    }
    assert!(visible(&f));
    for y in 132..148 {
        for x in 363..393 {
            f.0.swap(y * 800 + x, y * 800 + x + 44);
        }
    }
    assert!(!visible(&f));
    for y in 132..148 {
        for x in 363..393 {
            f.0.swap(y * 800 + x, y * 800 + x + 44);
        }
    }
    assert!(visible(&f));
    for y in 138..142 {
        f.0[y * 800 + 407..y * 800 + 437].fill(0x660000);
    }
    assert!(!visible(&f));
    assert!(matches_prompt(&f, true));
    for y in 132..148 {
        f.0[y * 800 + 407..y * 800 + 437].fill(0x002200);
    }
    assert!(!matches_prompt(&f, true));
}
