use super::*;
use crate::recording::capture::Area;

// The images are crops, not desktop coordinates. Place them in an 800 × 599
// client at several positions to check anchoring and both capture paths.
fn sample(n: usize, origin: Point) -> Vec<u8> {
    let path = std::env::var_os(format!("TREAD_{n}")).expect("Supply TREAD_1 through TREAD_7");
    let image = image::open(path).unwrap().into_rgb8();
    let mut buf = vec![0u8; Area::CLIENT.len()];
    for (x, y, p) in image.enumerate_pixels() {
        let (x, y) = (x as i32 + origin.0, y as i32 + origin.1);
        if Area::CLIENT.contains(x, y) {
            let i = 4 * (800 * y + x) as usize;
            let [r, g, b] = p.0;
            buf[i..i + 4].copy_from_slice(&[b, g, r, 255]);
        }
    }
    buf
}
fn strip(buf: &[u8]) -> Vec<u8> {
    let a = vision::STRIP;
    let mut out = Vec::with_capacity(a.len());
    for j in a.y..a.y + a.h {
        let i = 4 * (800 * j + a.x) as usize;
        out.extend_from_slice(&buf[i..i + 4 * a.w as usize]);
    }
    out
}
#[test]
#[ignore = "Requires the seven treadmill crops in TREAD_1 through TREAD_7"]
fn replay_treadmill_screenshots() {
    for offset in [0, 12, -18] {
        let v = vision::read(&sample(1, (280, 219 + offset)), None);
        println!("Focus {v:?}");
        let m = v.menu.unwrap();
        assert_eq!(m.page, Page::Focus);
        assert_eq!(m.focus(5), (334, 278 + offset));
        assert_eq!(m.focus(6), (466, 278 + offset));
        let v = vision::read(&sample(2, (236, 177 + offset)), None);
        println!("Level {v:?}");
        let m = v.menu.unwrap();
        assert_eq!(m.page, Page::Levels(5));
        assert_eq!(m.level(5), (450, 352 + offset));
        let v = vision::read(&sample(3, (337, 268 + offset)), None);
        println!("Hand {v:?}");
        let (x, y) = v.hand.unwrap();
        assert!(x.abs_diff(400) <= 5 && y.abs_diff(315 + offset) <= 6);
    }
    for (n, k, px, py) in [
        (4, b'A', 220, 53),
        (5, b'W', 47, 35),
        (6, b'D', 36, 41),
        (7, b'S', 43, 26),
    ] {
        for center in [(220, 212), (409, 255), (575, 223), (434, 363)] {
            let buf = sample(n, (center.0 - px, center.1 - py));
            let v = vision::read(&buf, None);
            println!("{} {center:?} => {:?}", k as char, v.key);
            assert_eq!(v.key, Some(Prompt { key: k, center }));
            if center.1 < 300 {
                assert_eq!(vision::prompt(&strip(&buf), vision::STRIP, None), v.key);
            }
        }
    }
}

fn floor() -> View {
    View {
        hunger: Some(65),
        stamina: Some(232),
        ..View::default()
    }
}
fn menu(page: Page) -> View {
    let y = if page == Page::Focus { 311 } else { 437 };
    View {
        menu: Some(Menu { page, y }),
        leave: true,
        ..floor()
    }
}
fn hand() -> View {
    View {
        hand: Some((400, 318)),
        leave: true,
        ..floor()
    }
}
fn playing(key: u8, x: i32) -> View {
    View {
        leave: true,
        timer: Some(Timer::Double),
        key: Some(Prompt {
            key,
            center: (x, 215),
        }),
        ..floor()
    }
}

#[test]
fn every_unlocked_prefix_and_each_manual_choice() {
    for best in 0..=5 {
        for requested in 0..=5 {
            let mut s = Session {
                settings: Settings {
                    level: requested,
                    ..Settings::default()
                },
                ..Default::default()
            };
            let v = menu(Page::Levels(best));
            let first = s.step(v, false, 60);
            if best == 0 || best < requested {
                assert!(first.is_err());
                assert_eq!(s.tries, 0);
                continue;
            }
            assert_eq!(first, Ok(None));
            let expected = if requested == 0 { best } else { requested };
            assert_eq!(
                s.step(v, false, 80),
                Ok(Some(Command::Level(v.menu.unwrap(), expected)))
            );
            for t in (100..8900).step_by(200) {
                // No wallet reading, no duplicate payment.
                assert_eq!(s.step(v, false, t), Ok(None));
            }
            assert_eq!(s.tries, 1);
            assert!(s.step(v, false, 9350).is_err());
        }
    }
}

#[test]
fn twenty_sessions_per_stat_with_target_changes_and_lingering_tiles() {
    for mode in [5, 6] {
        let mut treadmill = Treadmill::default();
        treadmill.start(mode);
        assert_eq!(treadmill.mode(), Some(mode));
        for round in 0..20 {
            let base = round * 80000;
            let s = &mut treadmill.session;
            let best = (round % 5 + 1) as u8;
            let partial = View {
                stamina: Some(231),
                ..floor()
            };
            for t in [100, 1200, 11500, 13500] {
                assert_eq!(s.step(partial, false, base + t), Ok(None));
                assert_eq!(s.tries, 0);
            }
            assert_eq!(s.step(floor(), false, base + 13600), Ok(None));
            assert_eq!(
                s.step(floor(), false, base + 13620),
                Ok(Some(Command::Approach))
            );
            let a = menu(Page::Focus);
            assert_eq!(s.step(a, false, base + 13800), Ok(None));
            let focus = s.step(a, false, base + 13820).unwrap().unwrap();
            assert_eq!(
                focus.point(mode),
                Some((if mode == 5 { 334 } else { 466 }, 278))
            );
            let b = menu(Page::Levels(best));
            assert_eq!(s.step(b, false, base + 14000), Ok(None));
            assert_eq!(
                s.step(b, false, base + 14020),
                Ok(Some(Command::Level(b.menu.unwrap(), best)))
            );
            assert_eq!(s.step(hand(), false, base + 14300), Ok(None));
            assert_eq!(
                s.step(hand(), false, base + 14320),
                Ok(Some(Command::Hand((400, 318))))
            );
            let start = base + 15000;
            for k in 0..120 {
                let key = b"WASDDWSA"[k % 8];
                let mut v = playing(key, 210 + (k % 7) as i32 * 55);
                let now = start + k as u64 * 500;
                if k >= 100 {
                    v.timer = Some(Timer::Single);
                }
                assert_eq!(s.step(v, false, now), Ok(Some(Command::Press(key))));
                assert_eq!(s.step(v, false, now + 56), Ok(None));
                assert_eq!(s.step(v, false, now + 160), Ok(None));
                assert_eq!(s.step(v, false, now + 367), Ok(None));
            }
            assert_eq!(s.presses, 120);
            for offset in [0, 100, 376] {
                assert_eq!(s.step(partial, false, start + 60000 + offset), Ok(None));
            }
            assert_eq!(s.rounds, round as u32 + 1);
            assert_eq!(s.presses, 0);
            assert_eq!(s.phase, Phase::Approach);
        }
        treadmill.stop("Stopped");
        assert_eq!(treadmill.mode(), None);
        assert_eq!(treadmill.interval_ms(), None);
        assert!(treadmill.result(mode).unwrap().contains("20 rounds"));
    }
}

#[test]
fn interrupted_frames_do_not_count_as_finished_sessions() {
    let mut s = Session::default();
    let p = playing(b'A', 360);
    assert_eq!(s.step(p, false, 100), Ok(Some(Command::Press(b'A'))));
    assert_eq!(s.step(floor(), false, 1020), Ok(None));
    assert_eq!(s.step(View::default(), false, 1100), Ok(None));
    assert_eq!(s.rounds, 0);
    assert!(s.step(menu(Page::Focus), false, 1200).is_err());
    assert_eq!(s.rounds, 0);
    assert!(s.step(View::default(), false, 11200).is_err());
    assert_eq!(s.rounds, 0);
}

#[test]
fn no_hand_means_no_unverified_keys_or_accidental_station_clicks() {
    let mut s = Session::default();
    for t in (100..9000).step_by(100) {
        let mut v = playing(b'A', 360);
        v.leave = false;
        v.timer = None;
        assert_eq!(s.step(v, false, t), Ok(None));
        assert_eq!(s.step(View::default(), false, t), Ok(None));
    }
    assert_eq!(s.presses, 0);
    assert!(s.step(View::default(), false, 9050).is_err());
}

#[test]
fn eat_between_rounds_only_even_if_stamina_is_low() {
    let mut s = Session::default();
    let v = menu(Page::Focus);
    assert_eq!(s.step(v, true, 0), Ok(None));
    let leave = s.step(v, true, 20).unwrap().unwrap();
    assert_eq!(leave.point(5), Some((400, 311)));
    let resting = View {
        hunger: Some(22),
        stamina: Some(100),
        ..floor()
    };
    assert_eq!(s.step(resting, true, 800), Ok(Some(Command::Eat)));
    assert_eq!(s.step(resting, false, 1500), Ok(None));
    assert_eq!(s.tries, 0);
    let mut key = playing(b'S', 430);
    key.stamina = Some(15);
    assert_eq!(s.step(key, true, 2000), Ok(Some(Command::Press(b'S'))));
    assert_eq!(s.step(resting, true, 2050), Ok(None));
}

#[test]
fn the_last_aim_check_rejects_changed_levels_and_low_bars() {
    let v = menu(Page::Levels(4));
    let c = Command::Level(v.menu.unwrap(), 4);
    assert!(c.visible(v, false, Pacing::Optimal));
    assert!(!c.visible(menu(Page::Levels(3)), false, Pacing::Optimal));
    assert!(!c.visible(menu(Page::Focus), false, Pacing::Optimal));
    assert!(!c.visible(
        View {
            stamina: Some(231),
            ..v
        },
        false,
        Pacing::Optimal
    ));
    assert!(!c.visible(View { stamina: None, ..v }, false, Pacing::Optimal));
    assert!(!c.visible(View { hunger: None, ..v }, false, Pacing::Optimal));
    assert!(!c.visible(v, true, Pacing::Optimal));
    assert!(!c.visible(hand(), false, Pacing::Optimal));
    assert!(Command::Hand((400, 318)).visible(hand(), true, Pacing::Optimal));
    assert!(!Command::Approach.visible(v, false, Pacing::Optimal));
}

#[test]
fn saved_choices_are_separate_and_bad_values_fall_back_to_optimal() {
    let dir = std::env::temp_dir().join(format!(
        "mighty-rust-treadmill-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut tm = Treadmill::load(dir.clone());
    assert_eq!(tm.prefs, [Settings::default(); 2]);
    tm.configure(5, Change::Level(4));
    tm.configure(6, Change::Level(1));
    tm.configure(6, Change::Level(8));
    assert_eq!(profiles(&dir).map(|v| v.0), [4, 1]);
    tm.start(5);
    assert_eq!(tm.session.settings.level, 4);
    tm.configure(5, Change::Level(2));
    assert_eq!(profiles(&dir).map(|v| v.0), [4, 1]);
    tm.stop("Stopped");
    tm.configure(6, Change::Level(0));
    assert_eq!(profiles(&dir).map(|v| v.0), [4, 0]);
    let saved = dir.join("treadmill.txt");
    std::fs::write(&saved, "9\nmissing").unwrap();
    assert_eq!(profiles(&dir).map(|v| v.0), [0, 0]);
    std::fs::remove_file(saved).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
#[ignore = "Set TREAD_8 to the marked full-window treadmill screenshot"]
fn replay_treadmill_at_the_station() {
    let buf = sample(8, (-1, -31));
    let skipped = vision::read_frame(&buf, None, false);
    assert_eq!(skipped.stamina, None);
    assert!(skipped.hunger.is_some());
    assert_eq!(skipped.menu.unwrap().page, Page::Focus);
    let mut covered = buf.clone();
    let a = crate::combat::STAMINA_AREA;
    for row in a.y..a.y + a.h {
        let offset = 4 * (row * 800 + a.x) as usize;
        covered[offset..offset + 4 * a.w as usize].fill(0);
    }
    let held = crate::eat::vision::Frame::from_bgra(&covered);
    assert!(preview(&held, 5, (0, Pacing::FullStart)).contains("Waiting for full"));
    assert!(preview(&held, 5, (0, Pacing::NoStamCheck)).contains("Choose Stamina"));
    assert!(preview(&held, 6, (0, Pacing::NoStamCheck)).contains("Choose Running Speed"));
    let v = vision::read(&buf, None);
    println!("Station {v:?}");
    let m = v.menu.unwrap();
    assert_eq!(m.page, Page::Focus);
    assert_eq!(m.focus(5), (334, 290));
    assert_eq!(m.focus(6), (466, 290));
    assert!(v.full());
    assert!(v.hunger.is_some_and(|p| (50..=57).contains(&p)));
    assert!(v.cash.is_some());
    assert_eq!(v.hand, None);
    assert_eq!(v.key, None);
    let mut session = Session::default();
    assert_eq!(session.step(v, false, 48), Ok(None));
    assert_eq!(session.step(v, false, 64), Ok(Some(Command::Focus(m))));
}

#[test]
fn learns_twenty_seconds_then_answers_the_first_visible_tile_at_second_twenty() {
    let mut s = Session {
        level: Some(5),
        phase: Phase::Hand,
        ..Default::default()
    };
    let base = 1000;
    for second in 0..60 {
        let key = b"WASD"[second % 4];
        let mut v = playing(key, 380);
        v.stamina = Some(232u8.saturating_sub((second * 232 / 40) as u8));
        if second >= 40 {
            v.stamina = Some(0);
        }
        if second >= 50 {
            v.timer = Some(Timer::Single);
        }
        let t = base + second as u64 * 1000;
        assert_eq!(s.step(v, false, t), Ok(Some(Command::Press(key))));
        assert_eq!(s.step(v, false, t + 82), Ok(None));
        assert_eq!(s.grind.remaining, 0);
    }
    assert_eq!(s.settings.waits, [0, 0, 0, 0, 20]);
    assert_eq!(s.presses, 60);
    let next = base + 60000;
    assert_eq!(s.step(floor(), false, next), Ok(None));
    assert_eq!(s.step(floor(), false, next + 400), Ok(None));
    assert_eq!(s.rounds, 1);
    let m = menu(Page::Levels(5));
    for t in [500, 520] {
        s.step(m, false, next + t).unwrap();
    }
    for t in [700, 720] {
        s.step(hand(), false, next + t).unwrap();
    }
    let start = next + 1500;
    let v = playing(b'W', 315);
    for t in (0..20000).step_by(25) {
        assert_eq!(s.step(v, false, start + t), Ok(None));
        assert!(s.grind.remaining >= 1);
        assert_eq!(s.presses, 0);
    }
    assert_eq!(s.step(v, false, start + 19999), Ok(None));
    assert_eq!(
        s.step(v, false, start + 20000),
        Ok(Some(Command::Press(b'W')))
    );
    assert_eq!(s.grind.remaining, 0);
    assert_eq!(s.press(v.key, start + 20012), None);
    for second in 21..60 {
        let key = b"WASD"[(second - 20) % 4];
        let mut v = playing(key, 310);
        if second >= 50 {
            v.timer = Some(Timer::Single);
        }
        v.stamina = Some(((60 - second) * 232 / 40) as u8);
        assert_eq!(
            s.step(v, false, start + second as u64 * 1000),
            Ok(Some(Command::Press(key)))
        );
    }
    assert_eq!(s.presses, 40);
    assert_eq!(s.settings.waits, [0, 0, 0, 0, 20]);
}

#[test]
fn optimal_grind_obeys_cutoff_and_rejects_ambiguous_or_early_stamina_loss() {
    for (duration, expected) in [
        (8_000, None),
        (30_000, None),
        (31_000, Some(29)),
        (40_000, Some(20)),
        (55_000, Some(5)),
        (59_900, None),
        (60_000, None),
    ] {
        let mut g = Grind::default();
        g.pressed(1200);
        assert_eq!(g.observe(1200, Some(232)), None);
        let t = duration + 1200;
        assert_eq!(g.observe(t, Some(2)), None);
        assert_eq!(g.observe(t + 80, Some(0)), expected);
        assert_eq!(g.observe(t + 300, Some(0)), None);
        assert_eq!(g.observe(t + 600, Some(232)), None);
        assert_eq!(g.observe(t + 900, Some(1)), None);
        assert_eq!(g.observe(t + 990, Some(1)), None);
    }
    let mut g = Grind::default();
    g.pressed(0);
    for (t, p) in [
        (100, Some(232)),
        (38_000, Some(0)),
        (38_040, None),
        (38_080, Some(0)),
        (38_250, Some(64)),
        (39_000, Some(2)),
        (40_000, Some(0)),
    ] {
        assert_eq!(g.observe(t, p), None);
    }
    assert_eq!(g.observe(40_090, Some(1)), Some(20));
}
#[test]
fn off_switch_and_different_levels_skip_learned_delay() {
    for (level, enabled) in [(5, false), (2, true)] {
        let mut s = Session {
            level: Some(level),
            phase: Phase::Hand,
            settings: Settings {
                level: 0,
                pacing: if enabled {
                    Pacing::Optimal
                } else {
                    Pacing::FullStart
                },
                drains_idle: 0,
                waits: [0, 0, 0, 0, 20],
            },
            ..Default::default()
        };
        let v = playing(b'A', 375);
        assert_eq!(s.step(v, false, 100), Ok(Some(Command::Press(b'A'))));
        assert_eq!(s.grind.remaining, 0);
        assert_eq!(s.presses, 1);
    }
}

#[test]
fn get_up_clicks_stay_inside_the_marked_band_and_yield_to_keys_and_menus() {
    let mut spots = StationSpots::default();
    let mut old_x = 400i32;
    let mut lanes = [false; 5];
    for _ in 0..1000 {
        let (x, y) = spots.next();
        assert_eq!(y, 216);
        assert!((340..=464).contains(&x));
        assert!(old_x.abs_diff(x) >= 30);
        old_x = x;
        lanes[((x - 340) / 25) as usize] = true;
    }
    assert!(lanes.into_iter().all(|hit| hit));
    let mut s = Session::default();
    let mut v = playing(b'A', 360);
    s.step(v, false, 0).unwrap();
    assert!(!s.get_up(v, false, 51_000));
    v.timer = Some(Timer::Single);
    s.step(v, false, 51_000).unwrap();
    assert!(!s.get_up(v, false, 54_999));
    let mut taps = 0;
    for t in (55000..60000).step_by(8) {
        let key = b"WASD"[((t - 55000) / 400 % 4) as usize];
        v.key = playing(key, 405).key;
        let act = s.step(v, false, t).unwrap();
        if act.is_none() && s.get_up(v, false, t) {
            taps += 1;
        }
    }
    assert!((75..=90).contains(&taps), "taps={taps}");
    assert_eq!(s.presses, 14);
    assert!(!s.get_up(menu(Page::Focus), false, 60100));
    assert!(!s.get_up(menu(Page::Levels(4)), false, 60200));
    assert!(!s.get_up(hand(), false, 60300));
    assert!(!s.get_up(floor(), true, 60400));
    assert!(!s.get_up(View::default(), false, 60500));
    assert!(s.get_up(floor(), false, 60600));
    assert!(!s.get_up(floor(), false, 60610));
}
#[test]
fn a_flicker_is_not_a_second_prompt_but_a_new_tile_rearms_the_same_key() {
    let mut s = Session::default();
    let a = playing(b'D', 320);
    let mut gap = a;
    gap.key = None;
    for (ms, v, send) in [
        (0, a, true),
        (85, a, false),
        (130, gap, false),
        (144, a, false),
        (160, playing(b'D', 410), true),
        (170, gap, false),
        (202, gap, false),
        (210, playing(b'D', 410), true),
        (226, playing(b'S', 410), true),
    ] {
        assert_eq!(s.step(v, false, ms).unwrap().is_some(), send);
    }
}

#[test]
#[ignore = "Local gameplay captures, no input or window access"]
fn replay_treadmill_unlocked_rows_and_benchmark_strip() {
    // Mark the pixel masks for the locked suffix red and also simulate
    // partial occlusion. Incomplete rows must not select a cheaper level.
    let panel = sample(2, (236, 177));
    let rows = [229, 260, 290, 321, 352];
    let block = |b: &mut [u8], n: usize, locked: bool| {
        for y in rows[n] - 6..=rows[n] + 6 {
            for x in 392..=408 {
                let i = (800 * y + x) as usize * 4;
                if b[i] >= 134 {
                    if locked {
                        b[i] = 0;
                        b[i + 1] = 0;
                    } else {
                        b[i..i + 3].fill(90);
                    }
                }
            }
        }
    };
    for best in 0..=5 {
        let mut b = panel.clone();
        for n in best..5 {
            block(&mut b, n, true);
        }
        let v = vision::read(&b, None);
        assert_eq!(v.menu.unwrap().page, Page::Levels(best as u8));
        if best > 0 {
            block(&mut b, best - 1, false);
            assert!(vision::read(&b, None).menu.is_none());
        }
    }
    let mut broken = panel.clone();
    block(&mut broken, 1, true);
    assert!(vision::read(&broken, None).menu.is_none());
    let full = sample(8, (-1, -31));
    let mut frames = vec![strip(&full)];
    for (num, key, x, y) in [
        (4, b'A', 220, 53),
        (5, b'W', 47, 35),
        (6, b'D', 36, 41),
        (7, b'S', 43, 26),
    ] {
        let mut buf = full.clone();
        let center = (553, 247);
        let tile = sample(num, (center.0 - x, center.1 - y));
        for row in center.1 - 21..=center.1 + 21 {
            let i = ((row * 800 + center.0 - 21) * 4) as usize;
            buf[i..i + 43 * 4].copy_from_slice(&tile[i..i + 43 * 4]);
        }
        let a = strip(&buf);
        assert_eq!(
            vision::prompt(&a, vision::STRIP, None),
            Some(Prompt { key, center })
        );
        frames.push(a);
    }
    assert_eq!(vision::prompt(&frames[0], vision::STRIP, None), None);
    let mut us = vec![];
    for _ in 0..if cfg!(debug_assertions) { 1 } else { 150 } {
        for b in &frames {
            let start = Instant::now();
            std::hint::black_box(vision::prompt(std::hint::black_box(b), vision::STRIP, None));
            us.push(start.elapsed().as_micros());
        }
    }
    us.sort_unstable();
    println!(
        "512 x 176 prompt scan only, {} frames: median {} us, p95 {} us",
        us.len(),
        us[us.len() / 2],
        us[us.len() * 95 / 100]
    );
}

#[test]
fn private_timing_for_each_stat_and_level_survives_restart() {
    let dir = std::env::temp_dir().join(format!(
        "mighty-rust-treadmill-timing-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let mut tm = Treadmill::load(dir.clone());
    tm.prefs[0].waits = [1, 0, 15, 0, 20];
    tm.prefs[1].waits = [0, 15, 0, 0, 5];
    tm.configure(5, Change::Level(3));
    tm.configure(6, Change::Pacing(Pacing::FullStart));
    let mut tm = Treadmill::load(dir.clone());
    assert_eq!(tm.pacing(5), Pacing::Optimal);
    assert_eq!(tm.pacing(6), Pacing::FullStart);
    assert_eq!(tm.saved_timing(5).as_deref(), Some("L3  ·  15s wait"));
    assert_eq!(tm.saved_timing(6).as_deref(), Some("L5  ·  5s saved"));
    assert_eq!(tm.prefs[0].wait(Some(5)), 20);
    assert_eq!(tm.prefs[0].wait(Some(3)), 15);
    assert_eq!(tm.prefs[1].wait(Some(5)), 0);
    tm.configure(5, Change::Reset);
    assert!(!tm.has_timing(5));
    assert_eq!(tm.saved_timing(5), None);
    assert_eq!(tm.prefs[0].wait(Some(5)), 20);
    tm.configure(5, Change::Level(0));
    assert!(tm.has_timing(5));
    tm.configure(5, Change::Reset);
    tm.configure(6, Change::Pacing(Pacing::Optimal));
    let all = Settings::load(&dir);
    assert!(!all[0].has_timing());
    assert_eq!(all[1].wait(Some(5)), 5);
    let path = dir.join("treadmill.txt");
    std::fs::write(&path, "0 1 10 0 3 0 17\n4 0 0 0 0 21 0").unwrap();
    let mut old = Treadmill::load(dir.clone());
    assert_eq!(old.pacing(5), Pacing::Optimal);
    assert_eq!(old.pacing(6), Pacing::FullStart);
    assert_eq!(old.prefs[0].wait(Some(5)), 17);
    old.configure(5, Change::Pacing(Pacing::NoStamCheck));
    old.prefs[1].drains_idle = 8;
    old.save();
    let mut after = Treadmill::load(dir.clone());
    assert_eq!(after.pacing(5), Pacing::NoStamCheck);
    assert_eq!(after.prefs[0].wait(Some(5)), 0);
    assert_eq!(after.prefs[1].drains_idle, 8);
    assert_eq!(after.pacing(6), Pacing::FullStart);
    after.configure(5, Change::Pacing(Pacing::Optimal));
    assert_eq!(after.prefs[0].wait(Some(5)), 17);
    std::fs::remove_file(dir.join("treadmill.txt")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn no_stam_check_ignores_empty_partial_and_missing_stamina_at_every_step() {
    for stamina in [Some(0), Some(18), Some(231), None] {
        for mode in [5, 6] {
            let mut tm = Treadmill::default();
            tm.prefs[mode - 5].pacing = Pacing::NoStamCheck;
            tm.prefs[mode - 5].waits[4] = 20;
            tm.start(mode);
            let s = &mut tm.session;
            let world = View { stamina, ..floor() };
            let pick = View {
                stamina,
                ..menu(Page::Focus)
            };
            let level = View {
                stamina,
                ..menu(Page::Levels(5))
            };
            for round in 0..2 {
                let start = round * 63000;
                for (n, v, command) in [
                    (0, world, Command::Approach),
                    (1, pick, Command::Focus(pick.menu.unwrap())),
                    (2, level, Command::Level(level.menu.unwrap(), 5)),
                    (3, hand(), Command::Hand(hand().hand.unwrap())),
                ] {
                    let now = start + 50 + n * 300;
                    assert_eq!(s.step(v, false, now), Ok(None));
                    assert_eq!(s.step(v, false, now + 16), Ok(Some(command)));
                    assert!(command.visible(v, false, s.settings.pacing));
                    assert_eq!(s.rest, Rest::Ready);
                }
                let base = start + 1200;
                for k in 0..120 {
                    let key = b"WASD"[k % 4];
                    let mut p = playing(key, 320);
                    p.stamina = stamina;
                    if k >= 100 {
                        p.timer = Some(Timer::Single);
                    }
                    let t = base + k as u64 * 500;
                    assert_eq!(s.step(p, false, t), Ok(Some(Command::Press(key))));
                    assert_eq!(s.step(p, false, t + 80), Ok(None));
                }
                assert_eq!(s.grind.remaining, 0);
                assert_eq!(s.presses, 120);
                assert_eq!(s.rates.values, Readings::default());
                assert_eq!(s.settings.waits[4], 20);
                for dt in [60_000, 60_400] {
                    s.step(world, false, base + dt).unwrap();
                }
                assert_eq!(s.rounds, round as u32 + 1);
            }
        }
    }
}

#[test]
fn no_stam_check_preserves_hunger_menu_and_aim_guards() {
    let mut s = Session::default();
    s.settings.pacing = Pacing::NoStamCheck;
    let blank = View::default();
    assert_eq!(s.step(blank, false, 0), Ok(None));
    assert_eq!(s.step(blank, false, 100), Ok(None));
    let v = View {
        stamina: None,
        ..menu(Page::Levels(4))
    };
    let cmd = Command::Level(v.menu.unwrap(), 4);
    assert!(!cmd.visible(v, true, s.settings.pacing));
    assert!(!cmd.visible(View { hunger: None, ..v }, false, s.settings.pacing));
    assert!(!cmd.visible(menu(Page::Levels(3)), false, s.settings.pacing));
    assert_eq!(s.step(v, true, 200), Ok(None));
    assert_eq!(
        s.step(v, true, 220),
        Ok(Some(Command::Leave(v.menu.unwrap())))
    );
    let hungry = View {
        hunger: Some(12),
        ..blank
    };
    assert_eq!(s.step(hungry, true, 800), Ok(Some(Command::Eat)));
    let mut full = Session::default();
    full.settings.pacing = Pacing::FullStart;
    full.settings.waits[3] = 20;
    assert_eq!(full.step(v, false, 0), Ok(None));
    assert_eq!(full.step(v, false, 12_000), Ok(None));
    assert_eq!(full.rest, Rest::Waiting(None));
    assert_eq!(full.settings.wait(Some(4)), 0);
    assert!(!cmd.visible(v, false, full.settings.pacing));
}

fn bar(percent: f64) -> Option<u8> {
    Some((percent.clamp(0., 100.) * f64::from(rates::FULL) / 100.).round() as u8)
}

#[test]
fn slopes_use_elapsed_time_and_ignore_a_missing_or_glitched_hud() {
    let mut tracker = Tracker::default();
    for ms in (0..3400).step_by(80) {
        let level = if ms == 1600 { 0 } else { 232 };
        tracker.observe(Activity::Waiting, ms, Some(level));
    }
    assert_eq!(tracker.values.drain, None);
    assert_eq!(tracker.values.regen, None);
    tracker.observe(Activity::Waiting, 3500, None);
    assert_eq!(tracker.values.percent, None);
    let mut ms = 4000;
    for step in 0..175 {
        ms += [61, 98, 167, 75, 111][step % 5];
        let value = bar(100.0 - 2.5 * ((ms - 4000) as f64 / 1000.));
        tracker.observe(
            Activity::Running,
            ms,
            if step % 11 == 0 { None } else { value },
        );
    }
    assert!(tracker.values.drain.unwrap().abs_diff(250) < 8);
    assert!(tracker.capacity_ms().unwrap().abs_diff(40000) < 300);
    let start = ms + 100;
    for dt in (0..4100).step_by(82) {
        tracker.observe(Activity::Recovery, start + dt, bar(50. + dt as f64 * 0.005));
    }
    assert!(tracker.values.regen.unwrap().abs_diff(500) < 8);
    assert!((10..=11).contains(&tracker.values.refill_seconds(116).unwrap()));
    assert_eq!(tracker.capacity_ms(), None);
}

#[test]
fn exact_sixty_second_capacity_never_creates_an_opening_delay() {
    for duration in [40_000, 50_000, 60_000, 65_000] {
        let mut s = Session {
            level: Some(5),
            phase: Phase::Hand,
            ..Default::default()
        };
        for t in (0..60_000).step_by(80) {
            let mut v = playing(b"WASD"[(t / 400 % 4) as usize], 374);
            if t >= 50000 {
                v.timer = Some(Timer::Single);
            }
            v.stamina = bar(100. - 100. * t as f64 / duration as f64);
            s.step(v, false, t).unwrap();
        }
        assert_eq!(s.presses, 150);
        assert!(s.rates.capacity_ms().unwrap().abs_diff(duration) < 150);
        let expected = (60_000u64.saturating_sub(duration) / 1000) as u8;
        assert_eq!(s.settings.wait(Some(5)), expected, "{duration}");
        assert_eq!(s.settings.wait(Some(2)), 0);
    }
}

#[test]
fn drops_during_opening_cancel_wait_and_retrain_only_the_current_level() {
    let mut s = Session {
        phase: Phase::Hand,
        level: Some(4),
        ..Default::default()
    };
    s.settings.waits = [3, 5, 10, 20, 25];
    for ms in (0..3000).step_by(100) {
        let mut p = playing(b'W', 365);
        p.stamina = bar(100. - ms as f64 * 0.0025);
        let action = s.step(p, false, ms).unwrap();
        if ms < 1200 {
            assert_eq!(action, None);
        }
    }
    assert_eq!(s.presses, 1);
    assert_eq!(s.grind.remaining, 0);
    assert_eq!(s.settings.drains_idle, 8);
    assert_eq!(s.settings.waits, [3, 5, 10, 0, 25]);
    assert_eq!(s.settings.wait(Some(4)), 0);
    assert_eq!(s.settings.wait(Some(5)), 25);
    assert!(s.settings.has_timing());
    s.settings.level = 4;
    s.settings.clear_timing();
    assert_eq!(s.settings.drains_idle, 0);
    assert!(!s.settings.has_timing());
}

#[test]
fn opening_regen_can_reduce_the_remaining_recovery_time() {
    let mut fast = Grind::default();
    fast.start(20);
    let mut slow = Grind::default();
    slow.start(20);
    // At 10s, 50% remains. A 2.5%/s drain needs 40s at full charge.
    fast.adjust_recovery(10000, 116, 500);
    slow.adjust_recovery(10000, 116, 250);
    assert_eq!(fast.deadline_ms, 20000);
    assert_eq!(slow.deadline_ms, 25000);
    assert!(slow.waiting(24999));
    assert!(!slow.waiting(25000));
    let mut s = Session {
        phase: Phase::Hand,
        level: Some(5),
        ..Default::default()
    };
    s.settings.waits[4] = 20;
    for t in (0..20_000).step_by(100) {
        let mut v = playing(b'S', 430);
        v.stamina = bar(25. + t as f64 * 0.0025);
        assert_eq!(s.step(v, false, t), Ok(None));
    }
    assert!(s.grind.deadline_ms.abs_diff(25000) < 250);
    assert!(s.rates.values.regen.unwrap().abs_diff(250) < 10);
}

#[test]
fn successful_round_can_shorten_a_stale_wait_without_skipping_a_later_prompt() {
    let mut s = Session {
        phase: Phase::Hand,
        level: Some(3),
        ..Default::default()
    };
    s.settings.waits[2] = 20;
    for t in (0u64..60_000).step_by(80) {
        let mut v = playing(b"WASD"[(t / 400 % 4) as usize], 358);
        v.stamina = bar(100. - t.saturating_sub(20000) as f64 * 0.002);
        if t >= 50000 {
            v.timer = Some(Timer::Single);
        }
        s.step(v, false, t).unwrap();
    }
    s.step(floor(), false, 60_000).unwrap();
    s.step(floor(), false, 60_400).unwrap();
    assert_eq!(s.rounds, 1);
    assert_eq!(s.settings.wait(Some(3)), 10);
}

#[test]
fn exact_sixty_second_rate_recovers_from_an_old_one_second_wait() {
    let mut s = Session {
        phase: Phase::Hand,
        level: Some(5),
        ..Default::default()
    };
    s.settings.waits[4] = 1;
    for t in (0u64..60_000).step_by(80) {
        let mut v = playing(b"WASD"[(t / 400 % 4) as usize], 343);
        v.stamina = bar(100. - t.saturating_sub(1000) as f64 / 600.);
        s.step(v, false, t).unwrap();
    }
    s.step(floor(), false, 60_000).unwrap();
    s.step(floor(), false, 60_400).unwrap();
    assert_eq!(s.settings.wait(Some(5)), 0);
}

#[test]
fn compact_status_shows_current_stamina_rates_and_recovery_estimate() {
    let mut tm = Treadmill::default();
    tm.start(6);
    tm.session.phase = Phase::Playing;
    tm.session.level = Some(5);
    tm.session.rates.values = Readings {
        percent: Some(57),
        drain: Some(250),
        regen: Some(400),
    };
    tm.recent[1] = tm.session.rates.values;
    let (title, detail) = tm.labels();
    assert!(title.contains("57%"));
    assert!(detail.contains("−2.5%/s") && detail.contains("+4.0%/s"));
    assert_eq!(tm.rate_labels(6), ["2.50%/s", "4.00%/s"]);
    assert_eq!(tm.rate_labels(5), ["—", "—"]);
    tm.session.phase = Phase::Approach;
    tm.session.rest = Rest::Waiting(Some(132));
    assert!(tm.labels().1.contains("~11s to full"));
    tm.stop("Stopped");
    tm.prefs[1].pacing = Pacing::NoStamCheck;
    assert_eq!(tm.rate_labels(6), ["Off", "Off"]);
}

#[test]
fn stat_retries_change_x_without_crossing_to_the_other_button() {
    for mode in [5, 6] {
        let focus = menu(Page::Focus);
        let m = focus.menu.unwrap();
        let mut tm = Treadmill {
            mode,
            ..Default::default()
        };
        let (cx, cy) = m.focus(mode);
        let mut last = cx;
        for _ in 0..500 {
            let cmd = Command::Focus(m);
            let (x, y) = tm.menu_target(cmd);
            assert_eq!(y, cy);
            assert!((31..=44).contains(&(x - cx).abs()));
            assert!(x.abs_diff(last) >= 31);
            assert!(cmd.visible(focus, false, Pacing::Optimal));
            assert!(!cmd.visible(menu(Page::Levels(5)), false, Pacing::Optimal));
            assert_eq!(tm.station_aim, (x, y));
            last = x;
        }
        let lv = menu(Page::Levels(3));
        let cmd = Command::Level(lv.menu.unwrap(), 3);
        assert_eq!(tm.menu_target(cmd), cmd.point(mode).unwrap());
        let mut s = Session::default();
        assert_eq!(s.step(focus, false, 0), Ok(None));
        for i in 0..5 {
            assert_eq!(
                s.step(focus, false, 16 + i * 480),
                Ok(Some(Command::Focus(m)))
            );
            assert_eq!(s.step(focus, false, 32 + i * 480), Ok(None));
        }
        assert_eq!(s.step(lv, false, 2050), Ok(None));
        assert_eq!(s.step(lv, false, 2070), Ok(Some(cmd)));
    }
}

#[test]
#[ignore = "Treadmill start screen from the player's screenshot"]
fn replay_treadmill_hovered_stat_buttons() {
    let original = sample(8, (-1, -31));
    let m = vision::read(&original, None).menu.unwrap();
    for mode in [5, 6] {
        let (cx, y) = m.focus(mode);
        for dx in [-44, -31, 31, 44] {
            let mut buf = original.clone();
            for row in y - 6..=y + 6 {
                for col in cx - 56..=cx + 56 {
                    let i = ((row * 800 + col) * 4) as usize;
                    if (col - cx - dx).abs() <= 10 {
                        buf[i..i + 3].copy_from_slice(&[0, 0, 0]);
                    } else if (65..125).contains(&buf[i]) && buf[i].abs_diff(buf[i + 2]) < 10 {
                        buf[i..i + 3].fill(152);
                    }
                }
            }
            let v = vision::read(&buf, None);
            assert_eq!(v.menu, Some(m), "mode {mode} offset {dx}");
            assert!(Command::Focus(m).visible(v, false, Pacing::Optimal));
        }
    }
}

#[test]
fn switching_stats_saves_the_target_without_starting_or_copying_profiles() {
    let dir =
        std::env::temp_dir().join(format!("mighty-rust-treadmill-stat-{}", std::process::id()));
    let mut tm = Treadmill::load(dir.clone());
    assert_eq!(tm.selected_stat(), 5);
    tm.configure(5, Change::Level(2));
    tm.configure(6, Change::Level(4));
    tm.configure(5, Change::Pacing(Pacing::Optimal));
    tm.configure(6, Change::Pacing(Pacing::NoStamCheck));
    tm.select_stat(6);
    assert_eq!(tm.mode(), None);
    let mut tm = Treadmill::load(dir.clone());
    assert_eq!(tm.selected_stat(), 6);
    assert_eq!((tm.preference(6), tm.pacing(6)), (4, Pacing::NoStamCheck));
    tm.select_stat(5);
    assert_eq!((tm.preference(5), tm.pacing(5)), (2, Pacing::Optimal));
    tm.select_stat(99);
    assert_eq!(tm.selected_stat(), 5);
    tm.start(5);
    tm.select_stat(6);
    assert_eq!(tm.mode(), Some(5));
    assert_eq!(tm.selected_stat(), 5);
    tm.stop("Done");
    assert_eq!(Treadmill::load(dir.clone()).selected_stat(), 5);
    std::fs::remove_file(dir.join("treadmill-stat.txt")).unwrap();
    std::fs::remove_file(dir.join("treadmill.txt")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}
