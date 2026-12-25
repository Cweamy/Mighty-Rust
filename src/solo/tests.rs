use super::*;
use round::{Command, Phase, Session};
use vision::{Slot, View};

#[test]
fn food_only_run_never_counts_as_training_or_reuses_pending_tool_state() {
    let mut solo = Solo::default();
    solo.start(false);
    assert!(solo.farming());
    solo.session.phase = Phase::Bought;
    solo.start_food_test();
    assert!(solo.running() && solo.eating && !solo.farming());
    assert_eq!(solo.session.phase, Phase::Inspect);
    assert!(solo.food_test.is_some() && solo.pending.is_none());
    solo.stop("Complete");
    assert!(!solo.running() && !solo.eating && solo.food_test.is_none());
    solo.start(false);
    assert!(solo.farming());
}
fn center(i: i32, n: i32) -> i32 {
    (399.5 + (2 * i + 1 - n) as f64 * 34.6).round() as i32
}
// Use the actual inventory digits. A tile moved to a different hotkey must
// have the corresponding number, even when it's the only visible tile.
fn number(frame: &mut Frame, c: i32, key: i32) {
    static DIGITS: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let data = DIGITS.get_or_init(|| std::fs::read("target/ea5be.rgb").unwrap());
    for y in 499..511 {
        for dx in -30..-18 {
            let index = 3 * (y * 800 + center(key, 10) + dx) as usize;
            let ink = data[index..index + 3].iter().all(|&v| v > 145);
            let background = frame.0[(y * 800 + c) as usize];
            frame.0[(y * 800 + c + dx) as usize] = if ink { 0xffffff } else { background };
        }
    }
}
fn tile(frame: &mut Frame, c: i32, key: i32) {
    for y in 494..556 {
        for x in c - 31..=c + 31 {
            frame.0[(y * 800 + x) as usize] = 0x242424;
        }
    }
    number(frame, c, key);
}
fn insert_tile(f: &mut Frame, c: i32, img: &image::RgbImage, cx: i32, top: i32) {
    for dy in 0..62 {
        for dx in -31..=31 {
            let p = img.get_pixel((cx + dx) as u32, (top + dy) as u32);
            f.0[((494 + dy) * 800 + c + dx) as usize] = u32::from_be_bytes([0, p[0], p[1], p[2]]);
        }
    }
}
#[test]
#[ignore = "Local Solo tool tiles and full game HUD"]
fn replay_solo_cycle_from_captured_pixels() {
    let cfg = crate::eat::Config::default();
    let sim = Solo {
        spot: Some((134, 256)),
        ..Default::default()
    };
    let data = std::fs::read("target/ea5be.rgb").unwrap();
    let mut f = Frame(vec![0; 800 * 599]);
    for (i, p) in data.as_chunks::<3>().0.iter().take(800 * 151).enumerate() {
        f.0[i] = u32::from_be_bytes([0, p[0], p[1], p[2]]);
    }
    for y in [90, 98] {
        f.0[800 * y + 20..800 * y + 152].fill(0x9e3f3f);
    }
    let mut s = Session::default();
    let decide = |s: &mut Session, frame: &Frame, t| {
        let v = View::read(frame);
        s.step(v, v.hunger.is_some_and(|p| p <= cfg.low), t)
            .unwrap()
    };
    let raw = View::read(&f);
    assert!(Session::safe_to_buy(raw, false), "{raw:?}");
    assert!(sim.preview(&f, cfg).contains("buy once"));
    assert_eq!(decide(&mut s, &f, 0), None);
    assert_eq!(decide(&mut s, &f, 280), Some(Command::Buy));
    for (file, cx, top, t, act) in [
        ("SOLO_GRAY", 51, 4, 700, Command::Key(0)),
        ("SOLO_YELLOW", 62, 10, 950, Command::Start),
    ] {
        let img = image::open(std::env::var_os(file).unwrap())
            .unwrap()
            .into_rgb8();
        insert_tile(&mut f, center(0, 1), &img, cx, top);
        number(&mut f, center(0, 1), 0);
        assert_eq!(decide(&mut s, &f, t), None);
        assert_eq!(decide(&mut s, &f, t + 140), Some(act));
        let expected = if act == Command::Start {
            "would click once"
        } else {
            "press 1"
        };
        assert!(sim.preview(&f, cfg).contains(expected));
    }
    let full = f.0.clone();
    let meter = |f: &mut Frame, width: usize| {
        for y in 108..113 {
            let start = y * 800 + 18;
            f.0[start..start + width].copy_from_slice(&full[start..start + width]);
            f.0[start + width..start + 238].fill(0x444444);
            f.0[start + width..start + (width + 20).min(238)].fill(0x9e3f3f);
        }
    };
    for n in 1..=9 {
        meter(&mut f, 238 - 24 * n);
        let px = vision::hp_strip(&strip_of(&f)).pixels().unwrap();
        assert_eq!(px as usize, 238 - 24 * n);
        assert_eq!(
            s.step(hp(px), false, 1100 + 500 * n as u64).unwrap(),
            (n == 9).then_some(Command::Stop)
        );
    }
    assert_eq!(s.target, Some(22));
    assert!(crate::combat::detect(&f).unwrap().red);
    f.0[(494 * 800)..].fill(0);
    for (t, width) in [
        (6300, 27),
        (6800, 32),
        (8000, 67),
        (13000, 228),
        (14500, 238),
    ] {
        meter(&mut f, width);
        assert_eq!(decide(&mut s, &f, t), None);
    }
    assert_eq!(decide(&mut s, &f, 14800), Some(Command::Buy));
    assert_eq!(s.rounds, 1);
    meter(&mut f, 0);
    assert!(sim.preview(&f, cfg).contains("would stop"));
    assert_eq!(s.step(View::read(&f), false, 14900), Err(round::DEAD));
}
#[test]
#[ignore = "Requires the Solo tile crops and inventory labels"]
fn replay_solo_tools() {
    for (file, cx, top, selected) in [("SOLO_GRAY", 51, 4, false), ("SOLO_YELLOW", 62, 10, true)] {
        let img = image::open(std::env::var_os(file).unwrap())
            .unwrap()
            .into_rgb8();
        let mut original = Frame(vec![0; 800 * 599]);
        insert_tile(&mut original, center(0, 1), &img, cx, top);
        let captured = View::read(&original);
        assert_eq!(captured.slot, Slot::Misplaced);
        assert_eq!(captured.equipped, selected.then_some(1));
        for n in 1..=10 {
            for i in 0..n.min(2) {
                let mut f = Frame(vec![0; 800 * 599]);
                for pos in 0..n {
                    tile(&mut f, center(pos, n), pos);
                }
                let c = center(i, n);
                insert_tile(&mut f, c, &img, cx, top);
                if i == 0 {
                    number(&mut f, c, i);
                }
                let bar = f.hotbar_view();
                assert_eq!(bar.slots.len(), n as usize, "hotbar {file} n={n} i={i}");
                let v = View::read(&f);
                assert_eq!(
                    v.slot,
                    if i == 0 { Slot::Tool } else { Slot::Misplaced },
                    "{file} n={n} i={i}"
                );
                assert_eq!(v.equipped, selected.then_some(i as usize));
                assert!(f.possible_hotbar());
            }
        }
    }
}
#[test]
#[ignore = "Local HUD and speed samples"]
fn replay_solo_hud() {
    for (id, expected) in [("c7f27", 99), ("6518b", 55), ("ea5be", 100)] {
        let bytes = std::fs::read(format!("target/{id}-hp.rgb")).unwrap();
        let mut frame = Frame(vec![0; 800 * 599]);
        for (i, p) in bytes.as_chunks::<3>().0.iter().enumerate() {
            frame.0[i / 270 * 800 + i % 270] = u32::from_be_bytes([0, p[0], p[1], p[2]]);
        }
        let width = View::read(&frame).hp.pixels().unwrap();
        let strip = strip_of(&frame);
        assert_eq!(vision::hp_strip(&strip), Meter::Pixels(width));
        assert!(health_percent(width).abs_diff(expected) <= 1);
    }
    for name in ["ea5be", "1a789"] {
        let bytes = std::fs::read(format!("target/{name}.rgb")).unwrap();
        let frame = Frame(
            bytes
                .as_chunks::<3>()
                .0
                .iter()
                .map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]]))
                .collect(),
        );
        let view = View::read(&frame);
        assert!(
            matches!(view.slot, Slot::Other | Slot::Inventory),
            "{name} {view:?}"
        );
        assert!(!Session::safe_to_buy(view, false));
    }
}
fn strip_of(frame: &Frame) -> Vec<u8> {
    let a = HEALTH_AREA;
    let mut pixels = Vec::with_capacity(a.len());
    for y in a.y..a.y + a.h {
        for x in a.x..a.x + a.w {
            pixels.extend_from_slice(&frame.0[(y * 800 + x) as usize].to_le_bytes());
        }
    }
    pixels
}

const FULL: u8 = 238;

fn view(hp: u8, slot: Slot) -> View {
    View {
        hp: Meter::Pixels(hp),
        hunger: Some(70),
        slot,
        equipped: None,
    }
}
fn equipped(hp: u8) -> View {
    View {
        equipped: Some(0),
        ..view(hp, Slot::Tool)
    }
}
fn hp(px: u8) -> View {
    View {
        hp: Meter::Pixels(px),
        ..View::default()
    }
}
fn running() -> Session {
    let mut s = Session::default();
    assert_eq!(s.step(equipped(FULL), false, 0), Ok(None));
    assert_eq!(s.step(equipped(FULL), false, 240), Ok(Some(Command::Start)));
    s
}

#[test]
fn full_cycle_buys_once_selects_stops_clicks_once_then_needs_confirmed_full_healing() {
    let mut s = Session::default();
    for t in (0..3000).step_by(100) {
        assert_eq!(s.step(view(195, Slot::Empty), false, t), Ok(None));
    }
    let mut now = 3000;
    for round in 0..20 {
        let empty = view(FULL, Slot::Empty);
        for t in [0, 90, 230] {
            assert_eq!(s.step(empty, false, now + t), Ok(None));
        }
        assert_eq!(s.step(empty, false, now + 240), Ok(Some(Command::Buy)));
        for t in [500, 700, 900] {
            assert_eq!(s.step(empty, false, now + t), Ok(None));
        }
        for (t, action) in [(1100, None), (1230, Some(Command::Key(0)))] {
            assert_eq!(s.step(view(FULL, Slot::Tool), false, now + t), Ok(action));
        }
        assert_eq!(s.step(view(FULL, Slot::Tool), false, now + 1400), Ok(None));
        assert_eq!(s.step(equipped(FULL), false, now + 1480), Ok(None));
        assert_eq!(
            s.step(equipped(FULL), false, now + 1600),
            Ok(Some(Command::Start))
        );
        now += 1600;
        for tick in 1..=9 {
            now += 750;
            let sample = hp(FULL - 24 * tick);
            let action = s.step(sample, true, now);
            assert_eq!(s.drain.peak, 24);
            assert_eq!(s.target, Some(22));
            assert_eq!(action, Ok((tick == 9).then_some(Command::Stop)));
            assert_eq!(s.step(sample, true, now + 32), Ok(None));
        }
        assert_eq!(s.phase, Phase::Stopping);
        assert_eq!(s.step(hp(22), true, now + 2500), Ok(None));
        assert_eq!(s.step(hp(30), true, now + 3000), Ok(None));
        assert_eq!(s.phase, Phase::Healing);
        assert_eq!(
            s.step(view(31, Slot::Empty), true, now + 3300),
            Ok(Some(Command::Eat))
        );
        for t in 1..=20 {
            assert_eq!(
                s.step(
                    view(31 + t * 10, Slot::Empty),
                    false,
                    now + 3500 + 500 * u64::from(t)
                ),
                Ok(None)
            );
        }
        now += 14000;
        assert_eq!(s.rounds, round);
    }
    assert_eq!(s.rounds, 19);
}
#[test]
fn predicts_last_safe_tick_across_rates_and_capture_intervals() {
    for step in [
        3, 5, 7, 10, 13, 17, 21, 23, 24, 25, 35, 43, 48, 62, 82, 110, 125,
    ] {
        for interval in [240, 337, 500, 735, 1100, 1950] {
            let mut s = running();
            let mut remaining = FULL;
            let mut now = 240;
            let mut target = None;
            loop {
                now += interval;
                remaining = remaining.checked_sub(step).expect("late cutoff");
                let command = s.step(hp(remaining), false, now).unwrap();
                assert!(remaining > 5, "step {step} ended at {remaining}");
                assert_eq!(*target.get_or_insert(s.target), s.target);
                if command == Some(Command::Stop) {
                    assert_eq!(s.target, Some(remaining));
                    assert!(remaining <= step + 5);
                    break;
                }
                assert_eq!(command, None);
                assert!(remaining > step + 5);
                assert_eq!(s.step(hp(remaining), false, now + 16), Ok(None));
            }
        }
    }
}
#[test]
fn animated_damage_and_late_frames_do_not_look_like_many_tiny_hits() {
    let mut s = running();
    for tick in 0..8 {
        let base = 500 + tick as u64 * 550;
        for (dt, delta) in [(0, 3), (27, 10), (50, 18), (97, 24)] {
            assert_eq!(
                s.step(hp(FULL - tick * 24 - delta), false, base + dt),
                Ok(None)
            );
        }
        assert_eq!(s.drain.peak, 24);
    }
    assert_eq!(s.step(hp(22), false, 5100), Ok(Some(Command::Stop)));
    let mut s = running();
    assert_eq!(s.step(hp(214), false, 500), Ok(None));
    assert_eq!(s.step(hp(190), false, 600), Ok(None));
    assert_eq!(s.drain.peak, 48);
    assert_eq!(s.step(hp(85), false, 1300), Ok(Some(Command::Stop)));
}

#[test]
fn valid_zero_hp_stops_every_phase_and_blank_frames_are_distinct() {
    let mut f = Frame(vec![0; 800 * 599]);
    assert_eq!(vision::hp_strip(&strip_of(&f)), Meter::Hidden);
    let a = HEALTH_AREA;
    for n in 0..=FULL {
        for y in a.y..a.y + a.h {
            for x in a.x..a.x + a.w {
                f.0[(y * 800 + x) as usize] = if x < a.x + i32::from(n) {
                    0xf88d43
                } else if x < 170 {
                    0xa23d3d
                } else {
                    0x444444
                };
            }
        }
        assert_eq!(vision::hp_strip(&strip_of(&f)), Meter::Pixels(n));
    }
    for phase in [
        Phase::Inspect,
        Phase::Clearing,
        Phase::Bought,
        Phase::Equipping,
        Phase::Active,
        Phase::Stopping,
        Phase::Healing,
    ] {
        let mut s = Session::default();
        s.phase = phase;
        assert_eq!(s.step(hp(0), true, 250), Err(round::DEAD));
        assert_eq!(s.rounds, 0);
    }
    let mut s = running();
    assert_eq!(s.step(hp(220), false, 710), Ok(None));
    assert_eq!(s.step(View::default(), false, 800), Ok(None));
    assert!(s.step(View::default(), false, 1042).is_err());
}

#[test]
fn crop_rejects_damage_trails_overlays_floods_and_partial_reads() {
    let a = HEALTH_AREA;
    assert_eq!(vision::hp_strip(&[]), Meter::Hidden);
    assert_eq!(vision::hp_strip(&vec![0; a.len()]), Meter::Hidden);
    assert_eq!(
        Meter::read(|x, _| if !(84..=140).contains(&x) {
            (235, 135, 67)
        } else {
            (55, 55, 55)
        }),
        Meter::Hidden
    );
    assert_eq!(
        Meter::read(|x, y| if x < 84 || y == 108 {
            (235, 135, 67)
        } else {
            (55, 55, 55)
        }),
        Meter::Hidden
    );
    assert_eq!(
        Meter::read(|x, _| if x < 84 {
            (235, 135, 67)
        } else {
            (159, 61, 61)
        }),
        Meter::Pixels(66)
    );
}

#[test]
fn refuses_uncertain_or_wrong_slots_and_never_repeats_an_unconfirmed_purchase() {
    let empty = view(FULL, Slot::Empty);
    for slot in [
        Slot::Other,
        Slot::Misplaced,
        Slot::Unreadable,
        Slot::Inventory,
    ] {
        let mut s = Session::default();
        let v = view(FULL, slot);
        assert!(!Session::safe_to_buy(v, false));
        for t in [0, 100, 260, 2000] {
            assert!(!matches!(s.step(v, false, t), Ok(Some(_))));
        }
        assert!(s.step(v, false, 4200).is_err());
    }
    assert!(!Session::safe_to_buy(empty, true));
    assert!(!Session::safe_to_buy(view(230, Slot::Empty), false));
    assert!(!Session::safe_to_buy(
        View {
            equipped: Some(1),
            ..empty
        },
        false
    ));
    assert!(!Session::safe_to_buy(
        View {
            hunger: None,
            ..empty
        },
        false
    ));
    let mut s = Session::default();
    assert_eq!(s.step(empty, false, 0), Ok(None));
    assert_eq!(s.step(empty, false, 250), Ok(Some(Command::Buy)));
    for t in (300..5700).step_by(80) {
        assert_eq!(s.step(empty, false, t), Ok(None));
    }
    assert!(
        s.step(empty, false, 6500)
            .unwrap_err()
            .contains("Purchase unconfirmed")
    );
}

#[test]
fn clears_held_item_waits_for_equip_and_never_issues_a_second_start_click() {
    let mut s = Session::default();
    let selected = View {
        equipped: Some(9),
        ..view(FULL, Slot::Empty)
    };
    assert_eq!(s.step(selected, false, 0), Ok(None));
    assert_eq!(s.step(selected, false, 300), Ok(Some(Command::Key(9))));
    assert_eq!(s.step(selected, false, 700), Ok(None));
    assert_eq!(s.step(view(FULL, Slot::Empty), false, 800), Ok(None));
    assert_eq!(
        s.step(view(FULL, Slot::Empty), false, 900),
        Ok(Some(Command::Buy))
    );
    assert_eq!(s.step(view(FULL, Slot::Tool), false, 1100), Ok(None));
    assert_eq!(
        s.step(view(FULL, Slot::Tool), false, 1200),
        Ok(Some(Command::Key(0)))
    );
    assert_eq!(s.step(view(FULL, Slot::Tool), false, 2000), Ok(None));
    assert!(s.step(view(FULL, Slot::Tool), false, 4300).is_err());
    let mut s = running();
    assert_eq!(s.step(equipped(FULL), false, 7500), Ok(None));
    assert!(
        s.step(equipped(FULL), false, 8500)
            .unwrap_err()
            .contains("No HP drain")
    );
}

#[test]
fn verified_recovery_reuses_remaining_tool_and_hp_must_stay_full() {
    let mut s = running();
    assert_eq!(s.step(hp(118), false, 500), Ok(Some(Command::Stop)));
    assert_eq!(s.step(hp(118), false, 1000), Ok(None));
    assert_eq!(s.step(hp(125), false, 1500), Ok(None));
    assert_eq!(s.phase, Phase::Healing);
    for (t, h) in [
        (1600, 190),
        (1700, FULL),
        (1810, 235),
        (1900, FULL),
        (2130, FULL),
    ] {
        assert_eq!(s.step(equipped(h), false, t), Ok(None));
    }
    assert_eq!(
        s.step(equipped(FULL), false, 2140),
        Ok(Some(Command::Start))
    );
    assert_eq!(s.rounds, 1);
    assert_eq!(s.drain.peak, 0);
    assert_eq!(s.target, None);
    let mut s = running();
    assert_eq!(s.step(hp(110), false, 500), Ok(Some(Command::Stop)));
    assert!(
        s.step(hp(98), false, 1300)
            .unwrap_err()
            .contains("still falling")
    );
    let mut s = running();
    assert_eq!(s.step(hp(110), false, 500), Ok(Some(Command::Stop)));
    assert!(
        s.step(hp(110), false, 26000)
            .unwrap_err()
            .contains("Healing")
    );
}

#[test]
fn solo_and_speed_buy_spots_are_independent_and_preview_never_farms() {
    let dir = std::env::temp_dir().join(format!("mighty-rust-solo-spot-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let mut speed = crate::speed::Speed::load(dir.clone());
    speed.save(Some((70, 120)));
    let mut solo = Solo::load(dir.clone());
    solo.start(true);
    assert!(!solo.running());
    solo.save(Some((802, 20)));
    assert_eq!(solo.spot, None);
    solo.save(Some((309, 100)));
    let mut solo = Solo::load(dir.clone());
    assert_eq!(solo.spot, Some((309, 100)));
    assert_eq!(crate::speed::Speed::load(dir.clone()).spot, Some((70, 120)));
    solo.start(true);
    assert!(solo.running() && solo.preview);
    assert!(solo.labels().1.contains("No click"));
    solo.cancel(std::ptr::null_mut(), false, false);
    assert!(!solo.running());
    solo.save(None);
    assert_eq!(Solo::load(dir.clone()).spot, None);
    assert_eq!(crate::speed::Speed::load(dir.clone()).spot, Some((70, 120)));
    std::fs::remove_file(dir.join("strike-speed.txt")).unwrap();
    std::fs::remove_file(dir.join("solo-durability.txt")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn missing_bar_stop_requires_fresh_selection_and_no_evidence_of_death() {
    let hidden = View {
        hp: Meter::Hidden,
        ..equipped(70)
    };
    assert!(hidden.selected_for_stop());
    assert!(
        !View {
            hunger: None,
            ..hidden
        }
        .selected_for_stop()
    );
    assert!(
        !View {
            equipped: None,
            ..hidden
        }
        .selected_for_stop()
    );
    assert!(
        !View {
            equipped: Some(1),
            ..hidden
        }
        .selected_for_stop()
    );
    for slot in [
        Slot::Empty,
        Slot::Other,
        Slot::Misplaced,
        Slot::Inventory,
        Slot::Unreadable,
    ] {
        assert!(!View { slot, ..hidden }.selected_for_stop());
    }
    assert!(!equipped(0).selected_for_stop());
}
#[test]
fn temporary_obstructions_do_not_break_long_heals_or_start_a_purchase() {
    let mut s = running();
    assert_eq!(s.step(hp(100), false, 1000), Ok(Some(Command::Stop)));
    assert_eq!(s.step(hp(105), false, 1800), Ok(None));
    assert_eq!(s.phase, Phase::Healing);
    let empty = view(FULL, Slot::Empty);
    assert_eq!(s.step(empty, false, 30000), Ok(None));
    assert_eq!(s.step(view(FULL, Slot::Unreadable), false, 30190), Ok(None));
    assert_eq!(s.step(empty, false, 30400), Ok(None));
    assert_eq!(s.step(empty, false, 30640), Ok(Some(Command::Buy)));
}

#[test]
fn solo_hp_stays_readable_with_one_obscured_row_mid_drain() {
    let mut s = running();
    assert_eq!(s.step(hp(214), false, 650), Ok(None));
    let a = HEALTH_AREA;
    let mut strip = Vec::with_capacity(a.len());
    for y in 0..a.h {
        for x in 0..a.w {
            let color: u32 = match (x, y) {
                (_, 0) => 0x101010,
                (0..190, _) => 0xf88d43,
                (190..214, _) => 0x9e3f3f,
                _ => 0x444444,
            };
            strip.extend_from_slice(&color.to_le_bytes());
        }
    }
    for now in [1100, 1340] {
        let v = View {
            hp: vision::hp_strip(&strip),
            ..Default::default()
        };
        assert_eq!(s.step(v, false, now), Ok(None));
    }
    assert_eq!(s.hp, Some(190));
    assert_eq!(s.drain.peak, 24);
}

#[test]
fn solo_hp_rechecks_during_brief_obstruction_after_stop() {
    let mut s = running();
    assert_eq!(s.step(hp(110), false, 500), Ok(Some(Command::Stop)));
    for now in [650, 1000] {
        assert_eq!(s.step(View::default(), false, now), Ok(None));
    }
    assert_eq!(s.step(hp(115), false, 1150), Ok(None));
    assert_eq!(s.phase, Phase::Healing);
    assert_eq!(s.rounds, 0);
}

#[test]
#[ignore = "Local Roblox chat overlay and red HP captures"]
fn replay_solo_hp_chat_and_red_bar() {
    let rgb = std::fs::read("target/1a789.rgb").unwrap();
    let chat = Frame(
        rgb.as_chunks::<3>()
            .0
            .iter()
            .map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]]))
            .collect(),
    );
    assert_eq!(View::read(&chat).hp, Meter::Pixels(FULL));
    assert_eq!(vision::hp_strip(&strip_of(&chat)), Meter::Pixels(FULL));
    let red = image::open("target/fat434.png").unwrap().into_rgb8();
    let red = Frame(
        red.pixels()
            .map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]]))
            .collect(),
    );
    assert!(!Session::safe_to_buy(View::read(&red), false));
    assert_eq!(vision::hp_strip(&strip_of(&red)), Meter::Red);
    assert_eq!(
        running().step(View::read(&red), false, 900),
        Err(round::RED)
    );
}

#[test]
fn solo_hp_checks_new_frame_before_any_emergency_click() {
    let hidden = View {
        hp: Meter::Hidden,
        ..equipped(214)
    };
    let red = View {
        hp: Meter::Red,
        ..hidden
    };
    for (fresh, stamina, expected) in [
        (equipped(190), true, Ok(None)),
        (equipped(18), true, Ok(Some(Command::Stop))),
        (equipped(0), true, Err(round::DEAD)),
        (red, true, Err(round::RED)),
        (hidden, true, Ok(Some(Command::StopHidden))),
    ] {
        let mut s = running();
        assert_eq!(s.step(hp(214), false, 650), Ok(None));
        assert_eq!(
            s.step_checked(hidden, false, 700, || unreachable!()),
            Ok(None)
        );
        assert_eq!(s.hp, None);
        assert_eq!(
            s.step_checked(hidden, false, 939, || unreachable!()),
            Ok(None)
        );
        assert_eq!(
            s.step_checked(hidden, false, 940, || Some((fresh, stamina))),
            expected
        );
        if fresh.hp == Meter::Pixels(190) {
            assert_eq!(s.hp, Some(190));
            assert!(!s.rechecking());
            assert_eq!(s.phase, Phase::Active);
        }
    }
    for recheck in [None, Some((hidden, false)), Some((View::default(), true))] {
        let mut s = running();
        assert_eq!(s.step(hp(214), false, 650), Ok(None));
        assert_eq!(s.step(hidden, false, 700), Ok(None));
        assert!(s.step_checked(hidden, false, 940, || recheck).is_err());
    }
}

#[test]
fn solo_hp_loss_breaks_full_confirmation_and_never_restarts_a_stopped_tool() {
    let mut s = running();
    assert_eq!(s.step(hp(110), false, 500), Ok(Some(Command::Stop)));
    assert_eq!(
        s.step_checked(View::default(), false, 700, || unreachable!()),
        Ok(None)
    );
    assert_eq!(
        s.step_checked(View::default(), false, 2899, || unreachable!()),
        Ok(None)
    );
    assert!(
        s.step_checked(View::default(), false, 2900, || unreachable!())
            .is_err()
    );

    let mut s = Session::default();
    let empty = view(FULL, Slot::Empty);
    assert_eq!(s.step(empty, false, 0), Ok(None));
    assert_eq!(s.step(empty, false, 200), Ok(None));
    assert_eq!(s.step(View::default(), false, 240), Ok(None));
    assert_eq!(s.step(empty, false, 300), Ok(None));
    assert_eq!(s.step(empty, false, 539), Ok(None));
    assert_eq!(s.step(empty, false, 540), Ok(Some(Command::Buy)));
}

#[test]
fn solo_hp_pause_during_a_meal_requires_a_live_bar_to_resume() {
    let mut s = Session::default();
    assert_eq!(
        s.step(view(130, Slot::Empty), true, 0),
        Ok(Some(Command::Eat))
    );
    for t in [100, 140, 350, 1050] {
        assert_eq!(s.sample_hp(Meter::Hidden, t), Ok(None));
        assert_eq!(s.hp, None);
    }
    assert_eq!(s.sample_hp(Meter::Pixels(135), 1100), Ok(Some(135)));
    assert_eq!(s.sample_hp(Meter::Hidden, 1200), Ok(None));
    assert_eq!(s.sample_hp(Meter::Hidden, 3350), Ok(None));
    assert!(s.sample_hp(Meter::Hidden, 3400).is_err());
    assert_eq!(s.sample_hp(Meter::Pixels(0), 3450), Err(round::DEAD));
}

#[test]
fn solo_hp_tracks_wounds_through_chat_and_damage_fades() {
    let a = HEALTH_AREA;
    for n in 0..=a.w {
        for tint in [0, 20, 40, 60, 70] {
            for trail_r in [66, 88, 112, 136, 158] {
                let bar = Meter::read(|x, y| {
                    let i = x - a.x;
                    if y == a.y || y == a.y + 2 {
                        return (0, 0, 0);
                    }
                    let (r, g, b) = if i < n {
                        let span = (n - 1).max(1);
                        (
                            249 - 159 * i / span,
                            136 + 118 * i / span,
                            67 - 8 * i / span,
                        )
                    } else if i < n + 28 {
                        (trail_r, 61, 61)
                    } else {
                        (66, 66, 66)
                    };
                    let mix = |channel, chat| (channel * (100 - tint) + chat * tint) / 100;
                    (mix(r, 23), mix(g, 26), mix(b, 29))
                });
                assert_eq!(
                    bar,
                    Meter::Pixels(n as u8),
                    "width={n} tint={tint} trail={trail_r}"
                );
            }
        }
    }
    assert_eq!(Meter::read(|_, _| (91, 59, 40)), Meter::Hidden);
    assert_eq!(
        Meter::read(|_, y| if y < a.y + 2 {
            (245, 140, 65)
        } else {
            (0, 0, 0)
        }),
        Meter::Hidden
    );
}

#[test]
#[ignore = "Local full HP pixels with simulated damage and fading red trail"]
fn replay_solo_four_percent_ticks_past_85_percent() {
    // The stopped panel showed 85%, 4% loss and a 5% forecast. Those are
    // exactly four 9-pixel drops with 13 pixels left at the planned cutoff.
    let full = std::fs::read("target/ea5be-hp.rgb").unwrap();
    let a = HEALTH_AREA;
    let mut s = running();
    let mut old_missed = 0;
    for tick in 1..=25 {
        let n = a.w - 9 * tick;
        for dt in [0, 120, 280, 400] {
            let rgb = |x: i32, y: i32| {
                let dx = x - a.x;
                if dx < n {
                    let index = ((y * 270 + a.x + dx * a.w / n) * 3) as usize;
                    (
                        full[index] as i32,
                        full[index + 1] as i32,
                        full[index + 2] as i32,
                    )
                } else if dx < n + 18 {
                    if tick == 4 {
                        (111, 64, 64)
                    } else {
                        (158, 59, 59)
                    }
                } else {
                    (66, 66, 66)
                }
            };
            if tick == 4 && crate::combat::health_pixels(rgb).is_none() {
                old_missed += 1;
            }
            let meter = Meter::read(rgb);
            assert_eq!(meter, Meter::Pixels(n as u8));
            let v = View {
                hp: meter,
                ..Default::default()
            };
            let now = (tick * 600 + dt) as u64;
            let cmd = s.step_checked(v, false, now, || panic!("unexpected emergency stop"));
            assert_eq!(cmd, Ok((tick == 25 && dt == 0).then_some(Command::Stop)));
            if tick == 4 {
                assert_eq!(health_percent(s.hp.unwrap()), 85);
                assert_eq!(health_percent(s.drain.peak), 4);
                assert_eq!(health_percent(s.target.unwrap()), 5);
            }
        }
    }
    assert_eq!(old_missed, 4);
    assert_eq!(s.phase, Phase::Stopping);
    assert_eq!(s.step(hp(20), false, 16000), Ok(None));
    assert_eq!(s.phase, Phase::Healing);
    assert_eq!(s.step(view(FULL, Slot::Empty), false, 25000), Ok(None));
    assert_eq!(
        s.step(view(FULL, Slot::Empty), false, 25240),
        Ok(Some(Command::Buy))
    );
    assert_eq!(s.rounds, 1);
}

#[test]
fn solo_hp_uses_the_first_sustained_red_or_gray_edge() {
    let a = HEALTH_AREA;
    // Fading highlights and arbitrary non-meter pixels beyond a confirmed
    // edge must not invalidate an otherwise readable 85% bar.
    for (first, second) in [
        ((161, 61, 61), (67, 67, 67)),
        ((67, 67, 67), (161, 61, 61)),
        ((164, 78, 56), (72, 69, 68)),
        ((65, 37, 39), (36, 38, 40)),
    ] {
        let meter = Meter::read(|x, _| match x - a.x {
            0..87 => (245, 140, 65),
            87..89 => first, // isolated noise inside the filled part
            89..202 => (90, 252, 59),
            202..206 => first,
            206..222 => (38, 35, 89),
            _ => second,
        });
        assert_eq!(meter, Meter::Pixels(202), "edge {first:?}");
    }
}

#[test]
fn solo_hp_red_edge_precedes_gray_even_with_a_short_fill_artifact() {
    let a = HEALTH_AREA;
    for n in [5, 13, 22, 85, 120, 202, 218] {
        let meter = Meter::read(|x, _| {
            let dx = x - a.x;
            if dx < n {
                (240, 135, 65)
            } else if dx < n + 8 {
                (161, 61, 61)
            } else if dx < n + 10 {
                (212, 157, 64)
            } else {
                (67, 67, 67)
            }
        });
        assert_eq!(meter, Meter::Pixels(n as u8));
    }
}
