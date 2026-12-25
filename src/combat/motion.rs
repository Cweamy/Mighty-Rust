//! Screen-space movement evidence. The HUD cannot identify an animation asset.
//! Sample the existing combat frame only, with no extra captures or game access.
use super::Frame;

// Avoid the nameplate, quickbar, pointer, avatar and roster. Sample the avatar
// separately to reject identical frames when the game or capture has stalled.
const SCENE: [(i32, i32); 8] = [
    (48, 182),
    (180, 182),
    (48, 285),
    (180, 285),
    (48, 389),
    (180, 389),
    (306, 180),
    (426, 180),
];
const SAMPLES: usize = 16 * 14;
type Patch = [u8; SAMPLES];
fn luma(f: &Frame, x: i32, y: i32) -> i16 {
    let (r, g, b) = f.rgb(x, y);
    ((77 * r + 150 * g + 29 * b) >> 8) as i16
}
fn pos(index: usize) -> (i32, i32) {
    (6 + (index % 16) as i32 * 6, 6 + (index / 16) as i32 * 6)
}
struct Sample {
    at: u64,
    scene: [[(i16, i16); SAMPLES]; 8],
    avatar: Patch,
}
impl Sample {
    fn read(f: &Frame, at: u64) -> Self {
        Self {
            at,
            scene: SCENE.map(|(x, y)| {
                std::array::from_fn(|i| {
                    let (dx, dy) = pos(i);
                    let (x, y) = (x + dx, y + dy);
                    (
                        luma(f, x + 6, y) - luma(f, x - 6, y),
                        luma(f, x, y + 6) - luma(f, x, y - 6),
                    )
                })
            }),
            avatar: std::array::from_fn(|i| {
                let (dx, dy) = pos(i);
                luma(f, 350 + dx, 342 + dy) as u8
            }),
        }
    }

    // Prefer edges to raw colors: dark roads and sky can be nearly uniform
    // even at speed. Require persistent details in multiple regions.
    fn stalled_since(&self, old: &Self) -> bool {
        if self.at.saturating_sub(old.at) > 325 {
            return false;
        }
        let animated = self
            .avatar
            .iter()
            .zip(&old.avatar)
            .filter(|(a, b)| a.abs_diff(**b) >= 7)
            .take(8)
            .count()
            == 8;
        if !animated {
            return false;
        }
        let (mut edges, mut matched, mut stable) = (0, 0, 0);
        let (mut near, mut near_match) = (0, 0);
        for (i, (a, b)) in old.scene.iter().zip(&self.scene).enumerate() {
            let (mut support, mut same) = (0, 0);
            for (&(x, y), &(u, v)) in a.iter().zip(b) {
                if x.abs().max(y.abs()) >= 16 {
                    support += 1;
                    if x.abs_diff(u).max(y.abs_diff(v)) <= 9 {
                        same += 1;
                    }
                }
            }
            if support >= 4 && 2 * same >= support {
                stable += 1;
            }
            if SCENE[i].1 >= 285 {
                near += support;
                near_match += same;
            }
            edges += support;
            matched += same;
        }
        // Distant buildings can stay fixed while the road slides past.
        if near >= 35 && 100 * near_match < 15 * near {
            return false;
        }
        edges >= 64 && stable >= 2 && matched * 100 >= edges * 32
    }
}
#[derive(Default)]
pub(super) struct Watch {
    last: Option<Box<Sample>>,
    since: Option<u64>,
    quiet: u8,
    ignore_until: u64,
}
impl Watch {
    pub(super) fn reset(&mut self) {
        self.last = None;
        self.since = None;
        self.quiet = 0;
    }
    pub(super) fn turned(&mut self, now: u64) {
        self.reset();
        self.ignore_until = self.ignore_until.max(now + 160);
    }
    pub(super) fn blocked(&mut self, f: &Frame, now: u64) -> bool {
        if now < self.ignore_until {
            return false;
        }
        let sample = Sample::read(f, now);
        let Some(prev) = self.last.as_mut() else {
            self.last = Some(Box::new(sample));
            return false;
        };
        let quiet = sample.stalled_since(prev);
        let then = prev.at;
        **prev = sample;
        if !quiet {
            self.since = None;
            self.quiet = 0;
            return false;
        }
        self.quiet = self.quiet.saturating_add(1);
        let start = *self.since.get_or_insert(then);
        if self.quiet >= 3 && now.saturating_sub(start) >= 400 {
            self.reset();
            self.ignore_until = now + 1500;
            return true;
        }
        false
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::eat::vision::{HEIGHT, WIDTH};

    fn frame(offset: usize, body: u32) -> Frame {
        let mut f = Frame(vec![0; WIDTH * HEIGHT]);
        for (x, y) in SCENE {
            for j in y..y + 96 {
                for i in x..x + 108 {
                    let idx = j as usize * WIDTH + i as usize;
                    if ((i as usize + offset) / 12).is_multiple_of(2) {
                        f.0[idx] = 0xcccccc;
                    }
                }
            }
        }
        for j in 343..434 {
            f.0[j * WIDTH + 350..j * WIDTH + 454].fill(body);
        }
        f
    }
    #[test]
    fn wall_needs_three_supported_pairs_and_has_a_cooldown() {
        let still = frame(0, 0);
        let active = frame(0, 0xffffff);
        let mut w = Watch::default();
        for i in 0..=10 {
            assert_eq!(
                w.blocked(if i % 2 == 0 { &still } else { &active }, i * 150),
                i == 3
            );
        }
    }
    #[test]
    fn rejects_frozen_moving_blank_and_discontinuous_frames() {
        let a = frame(0, 0);
        let b = frame(12, 0xffffff);
        let mut w = Watch::default();
        for i in 0..10 {
            assert!(!w.blocked(if i % 2 == 0 { &a } else { &b }, i * 150));
        }
        for i in 10..20 {
            assert!(!w.blocked(&a, i * 150));
        }
        let mut c = frame(0, 0xffffff);
        for i in 20..30 {
            assert!(!w.blocked(if i % 2 == 0 { &a } else { &c }, i * 500));
        }
        c.0.fill(0);
        for i in 30..40 {
            c.0.fill(if i % 2 == 0 { 0x555555 } else { 0x101010 });
            assert!(!w.blocked(&c, 15000 + i * 150));
        }
    }
    #[test]
    fn moving_ground_overrides_a_fixed_skyline() {
        let a = frame(0, 0);
        let mut b = frame(12, 0xffffff);
        b.0[..285 * WIDTH].copy_from_slice(&a.0[..285 * WIDTH]);
        let mut w = Watch::default();
        for i in 0..10 {
            assert!(!w.blocked(if i % 2 == 0 { &a } else { &b }, i * 150));
        }
    }
    #[test]
    fn camera_motion_breaks_the_streak() {
        let mut w = Watch::default();
        for i in 0..9 {
            if i % 3 == 2 {
                w.turned(i * 150);
            }
            assert!(!w.blocked(&frame(0, if i % 2 == 0 { 0 } else { 0xffffff }), i * 150));
        }
    }
    #[test]
    #[ignore = "local 7 fps Run + list recordings, set MOVEMENT_CLIPS to a folder"]
    fn review_clips() {
        use std::{io::Read, process::Stdio};
        let root = std::env::var_os("MOVEMENT_CLIPS").unwrap();
        let mut files = std::fs::read_dir(root)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("Roster-") && n.ends_with(".mp4"))
            })
            .collect::<Vec<_>>();
        files.sort();
        assert!(!files.is_empty());
        let mut total = 0;
        let mut readable = 0;
        for file in files {
            let mut child = crate::recording::ffmpeg()
                .args(["-nostdin", "-i"])
                .arg(&file)
                .args([
                    "-an",
                    "-vf",
                    "scale=800:598",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "bgra",
                    "pipe:1",
                ])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut stream = child.stdout.take().unwrap();
            let mut buf = vec![0; WIDTH * 598 * 4];
            let mut frame = Frame(vec![0; WIDTH * HEIGHT]);
            let mut w = Watch::default();
            let mut i = 0;
            let mut detected = vec![];
            while stream.read_exact(&mut buf).is_ok() {
                for (d, b) in frame.0.iter_mut().zip(buf.as_chunks::<4>().0) {
                    *d = u32::from_le_bytes(*b);
                }
                if super::super::stamina(&frame).is_some() {
                    readable += 1;
                } else {
                    w.reset();
                }
                if w.blocked(&frame, i * 1000 / 7) {
                    detected.push(i);
                }
                i += 1;
            }
            assert!(child.wait().unwrap().success());
            total += i;
            println!(
                "{} {i} frames, possible stalls {detected:?}",
                file.file_name().unwrap().to_string_lossy()
            );
        }
        println!("Reviewed {total} frames, stamina readable in {readable}");
        assert!(total > 0);
    }
}
