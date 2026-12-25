use super::*;
use std::{hint::black_box, path::PathBuf};

fn close_to(p: Option<Point>, expected: Point) {
    let (x, y) = p.expect("prompt missing");
    assert!(
        (expected.0 - x).abs() <= 3 && (expected.1 - y).abs() <= 3,
        "{p:?} vs {expected:?}"
    );
}

// Optional local replay, with original window captures and a cropped start hand.
// No HWND, SendInput, persistent settings or game purchases in any of these tests.
fn frame(name: &str, origin: Point) -> Vec<u8> {
    let file = PathBuf::from(std::env::var_os(name).expect(name));
    let img = image::open(file).unwrap().into_rgb8();
    let mut buf = vec![0; 800 * 599 * 4];
    for (x, y, p) in img.enumerate_pixels() {
        let (x, y) = (x as i32 + origin.0, y as i32 + origin.1);
        if (0..800).contains(&x) && (0..599).contains(&y) {
            let offset = 4 * (y * 800 + x) as usize;
            let [r, g, b] = p.0;
            buf[offset..offset + 4].copy_from_slice(&[b, g, r, 255]);
        }
    }
    buf
}
#[test]
#[ignore = "Set LIFT_MENU, LIFT_HAND and LIFT_PLAY to the three PNG captures"]
fn replay_lifting_screenshots() {
    let menu = frame("LIFT_MENU", (-1, -31));
    let hand = frame("LIFT_HAND", (239, 165));
    let play = frame("LIFT_PLAY", (-1, -31));
    let m = Screen::full(&menu).read(false);
    let h = Screen::full(&hand).read(false);
    let p = Screen::full(&play).read(false);
    println!(
        "Weight {:?}, hand {:?}, target {:?}",
        m.menu, h.hand, p.target
    );
    assert_eq!(m.menu, Some(3));
    assert_eq!(m.stamina, Some(232));
    assert!(p.full_stamina());
    assert_eq!(Screen::full(&menu).hunger(), Some(58));
    assert_eq!(Screen::full(&play).hunger(), Some(58));
    assert_eq!(m.hand, None);
    assert_eq!(m.target, None);
    assert_eq!(m.timer, None);
    assert!(m.leave);
    close_to(h.hand, (386, 254));
    assert_eq!(h.menu, None);
    assert_eq!(p.menu, None);
    assert_eq!(p.timer, Some(Timer::Double));
    assert!(p.leave);
    close_to(p.target, (440, 265));
    let balance = m.cash.expect("menu money");
    assert!(!balance.short());
    let after = Screen::full(&play)
        .cash()
        .expect("balance after session fee");
    assert!(!after.short());
    assert!(balance.changed(after));
    let mut s = Session::default();
    assert_eq!(s.step(m, 350), Ok(None));
    assert_eq!(s.step(m, 366), Ok(Some(Click::Level(3))));
    assert_eq!(s.step(h, 700), Ok(Some(Click::Hand(h.hand.unwrap()))));
    assert_eq!(s.step(p, 1150), Ok(Some(Click::Target(p.target.unwrap()))));
    assert_eq!(s.step(p, 1166), Ok(None));
    for (buf, expected) in [
        (&menu, "Highest level 3"),
        (&hand, "Green hand"),
        (&play, "Yellow target"),
    ] {
        let frame = crate::eat::vision::Frame(
            buf.as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(u32::from_le_bytes)
                .collect(),
        );
        assert!(preview(&frame, Options::default()).starts_with(expected));
        if expected.starts_with("Highest") {
            for level in 1..=6 {
                let selection = preview(
                    &frame,
                    Options {
                        level,
                        protein: false,
                    },
                );
                if level <= 3 {
                    assert_eq!(
                        selection,
                        format!(
                            "Selected level {level} at {:?}",
                            Click::Level(level).point()
                        )
                    );
                } else {
                    assert_eq!(selection, "Selected level is locked");
                }
            }
        }
    }
    let begin = Instant::now();
    for _ in 0..1000 {
        black_box(Screen::full(black_box(&play)).read(true));
    }
    println!(
        "Mean playing-frame search over 1000 reads: {:?}",
        begin.elapsed() / 1000
    );
}

fn menu(level: u8) -> View {
    View {
        menu: Some(level),
        stamina: Some(232),
        leave: true,
        ..Default::default()
    }
}
fn playing(target: Option<Point>) -> View {
    View {
        timer: Some(Timer::Double),
        stamina: Some(232),
        target,
        leave: true,
        ..Default::default()
    }
}

#[test]
fn level_costs_one_click_even_on_a_slow_transition() {
    let mut s = Session::default();
    assert_eq!(s.step(View::default(), 350), Ok(Some(Click::Station)));
    assert_eq!(s.step(menu(2), 440), Ok(None));
    assert_eq!(s.step(menu(5), 460), Ok(None));
    assert_eq!(s.step(menu(5), 480), Ok(Some(Click::Level(5))));
    for t in (500..1210).step_by(16) {
        assert_eq!(s.step(menu(5), t), Ok(None));
    }
    for t in (1210..6900).step_by(16) {
        assert_eq!(s.step(View::default(), t), Ok(None));
    }
    assert_eq!(s.phase, Phase::WaitingHand);
    assert!(s.step(menu(5), 7450).is_err());
    let mut locked = Session::default();
    assert_eq!(locked.step(menu(0), 100), Ok(None));
    assert!(locked.step(menu(0), 116).is_err());
}

#[test]
fn hand_and_station_retries_are_bounded() {
    let mut s = Session::default();
    let station_limit = u64::from(STATION_ATTEMPTS) * RETRY_STATION_MS;
    for t in (0..station_limit).step_by(RETRY_STATION_MS as usize) {
        assert_eq!(s.step(View::default(), t), Ok(Some(Click::Station)));
        assert_eq!(s.step(View::default(), t + 10), Ok(None));
    }
    assert!(s.step(View::default(), station_limit).is_err());
    let mut s = Session::default();
    let h = View {
        hand: Some((392, 226)),
        ..Default::default()
    };
    let hand_limit = u64::from(HAND_ATTEMPTS) * RETRY_HAND_MS;
    for t in (0..hand_limit).step_by(RETRY_HAND_MS as usize) {
        assert_eq!(s.step(h, t), Ok(Some(Click::Hand((392, 226)))));
    }
    assert!(s.step(h, hand_limit).is_err());
}

#[test]
fn last_seconds_keep_new_targets_ahead_of_get_up_and_repeat_the_next_round() {
    let mut s = Session::default();
    let a = (180, 350);
    let b = (411, 251);
    let mut p = playing(Some(a));
    assert_eq!(s.step(p, 0), Ok(Some(Click::Target(a))));
    assert_eq!(s.step(p, 16), Ok(None));
    assert_eq!(s.step(p, 140), Ok(Some(Click::Target(a))));
    assert_eq!(s.targets, 1);
    p.timer = Some(Timer::Single);
    p.target = None;
    assert_eq!(s.step(p, 50_000), Ok(None));
    assert_eq!(s.step(p, 55_999), Ok(None));
    p.target = Some(b);
    assert_eq!(s.step(p, 56_000), Ok(Some(Click::Target(b))));
    assert_eq!(s.step(p, 56_016), Ok(Some(Click::Station)));
    p.target = Some(a);
    assert_eq!(s.step(p, 56_032), Ok(Some(Click::Target(a))));
    assert_eq!(s.step(p, 56_048), Ok(None));
    assert_eq!(s.step(p, 56_112), Ok(Some(Click::Target(a))));
    assert_eq!(s.step(p, 56_120), Ok(Some(Click::Station)));
    let away = View {
        stamina: Some(232),
        ..Default::default()
    };
    assert_eq!(s.step(away, 59_000), Ok(Some(Click::Station)));
    assert_eq!(s.step(away, 59_016), Ok(None));
    assert_eq!(s.rounds, 0);
    assert_eq!(s.step(away, 59_096), Ok(Some(Click::Station)));
    assert_eq!(s.rounds, 1);
    assert_eq!(s.targets, 0);
    assert_eq!(s.step(menu(6), 59_200), Ok(None));
    assert_eq!(s.step(menu(6), 59_216), Ok(Some(Click::Level(6))));
}

#[test]
fn short_dropout_never_buys_a_round_or_clicks_a_stale_target() {
    let mut s = Session::default();
    assert_eq!(s.step(playing(None), 0), Ok(None));
    assert_eq!(s.step(View::default(), 1000), Ok(None));
    assert_eq!(s.step(playing(None), 1050), Ok(None));
    assert_eq!(s.step(menu(4), 1300), Ok(None));
    assert!(s.step(menu(4), 1450).is_err());
    assert_eq!(s.rounds, 0);
}

fn rect(buf: &mut [u8], x: i32, y: i32, w: i32, h: i32, rgb: u32) {
    for j in y..y + h {
        for i in x..x + w {
            let at = ((j * 800 + i) * 4) as usize;
            buf[at..at + 4].copy_from_slice(&rgb.to_le_bytes());
        }
    }
}
fn with_leave() -> Vec<u8> {
    let mut buf = vec![0; 800 * 599 * 4];
    rect(&mut buf, 369, 431, 62, 11, 0x954949);
    buf
}
#[test]
fn all_weight_combinations_and_partial_menus() {
    for unlocked in 0..=6 {
        let mut buf = with_leave();
        for (i, y) in LEVELS.iter().enumerate() {
            rect(&mut buf, 320, y - 7, 160, 15, 0x5a5a5a);
            rect(
                &mut buf,
                350,
                y - 1,
                100,
                2,
                if i < unlocked { 0xf2f2f2 } else { 0xdb2828 },
            );
        }
        assert_eq!(Screen::full(&buf).read(false).menu, Some(unlocked as u8));
        rect(&mut buf, 320, LEVELS[1] - 7, 160, 15, 0);
        assert_eq!(Screen::full(&buf).read(false).menu, None);
    }
}
fn circle(buf: &mut [u8], (cx, cy): Point, r: i32, ring: bool) {
    for y in -r - 7..=r + 7 {
        for x in -r - 7..=r + 7 {
            let d = x * x + y * y;
            if d <= r * r {
                rect(buf, cx + x, cy + y, 1, 1, 0xb4b142);
            } else if ring && d <= (r + 7) * (r + 7) {
                rect(buf, cx + x, cy + y, 1, 1, 0xd9cda7);
            }
        }
    }
}

#[test]
fn unconfirmed_game_needs_a_rim_and_leave_is_never_a_click_target() {
    let mut buf = with_leave();
    rect(&mut buf, 50, 150, 600, 40, 0xffef00);
    circle(&mut buf, (294, 227), 17, false);
    assert_eq!(Screen::full(&buf).read(false).target, None);
    close_to(
        Screen::full(&buf).read_playing(None, None).target,
        (294, 227),
    );
    for x in 344..=456 {
        for y in 425..=448 {
            assert!(!vision::safe((x, y)));
        }
    }
    for level in 1..=6 {
        assert!(vision::safe(Click::Level(level).point()));
    }
    assert!(vision::safe(GET_UP));
    assert!(GET_UP.1 > LEVELS[5] + 18 && GET_UP.1 < 425);
}

#[test]
fn target_moves_and_changes_size_against_gym_colors() {
    for color in [0x000000, 0x9b8947, 0xFFFAE6, 0x822011] {
        let mut buf = with_leave();
        rect(&mut buf, 0, 60, 800, 350, color);
        for (pos, r) in [
            ((73, 135), 12),
            ((441, 264), 16),
            ((516, 255), 20),
            ((720, 335), 14),
        ] {
            circle(&mut buf, pos, r, true);
            let p = Screen::full(&buf).read(true).target;
            assert!(
                p.is_some(),
                "position={pos:?}, radius={r}, background={color:x}"
            );
            close_to(p, pos);
            rect(&mut buf, pos.0 - 32, pos.1 - 32, 65, 65, color);
        }
    }
}

#[test]
fn single_digit_and_clock_fallback_work_when_joining_late() {
    let mut buf = with_leave();
    rect(&mut buf, 390, 456, 20, 25, 0x42ff81);
    rect(&mut buf, 18, 121, 232, 5, 0x53b8ea);
    let v = Screen::full(&buf).read(false);
    assert_eq!(v.timer, Some(Timer::Single));
    let mut s = Session::default();
    assert_eq!(s.step(v, 1000), Ok(None));
    assert_eq!(s.step(v, 6999), Ok(None));
    assert_eq!(s.step(v, 7000), Ok(Some(Click::Station)));
    let mut s = Session::default();
    assert_eq!(s.step(playing(None), 0), Ok(None));
    let no_digits = View {
        stamina: Some(232),
        leave: true,
        ..Default::default()
    };
    assert_eq!(s.step(no_digits, 56_000), Ok(Some(Click::Station)));
    assert!(s.step(no_digits, 75_001).is_err());
}

#[test]
fn hand_precedes_timer_and_moving_targets_are_immediate() {
    let mut buf = with_leave();
    rect(&mut buf, 380, 456, 40, 4, 0x42ff81);
    rect(&mut buf, 380, 477, 40, 4, 0x42ff81);
    rect(&mut buf, 392, 240, 6, 22, 0x79ff98);
    rect(&mut buf, 387, 258, 23, 15, 0x79ff98);
    let mut s = Session::default();
    let h = Screen::full(&buf).read(false);
    assert_eq!(h.timer, Some(Timer::Double));
    assert!(matches!(s.step(h, 0), Ok(Some(Click::Hand(_)))));
    rect(&mut buf, 380, 230, 40, 50, 0);
    circle(&mut buf, (542, 210), 16, true);
    let p = Screen::full(&buf).read(false);
    assert!(matches!(s.step(p, 16), Ok(Some(Click::Target(_)))));
    for i in 2..=50 {
        let point = (180 + i * 10, 321);
        assert_eq!(
            s.step(playing(Some(point)), i as u64 * 16),
            Ok(Some(Click::Target(point)))
        );
    }
    assert_eq!(s.targets, 50);
    assert_eq!(s.step(playing(None), 56_500), Ok(None));
}

#[test]
fn fast_reentry_waits_for_stable_new_menu_and_selects_new_highest() {
    let mut s = Session::default();
    for round in 0..20 {
        let start = round * 60_000;
        let n = (round % 6 + 1) as u8;
        assert_eq!(s.step(menu(n), start), Ok(None));
        assert_eq!(s.step(menu(n), start + 16), Ok(Some(Click::Level(n))));
        let h = View {
            hand: Some((405, 277)),
            ..Default::default()
        };
        assert_eq!(s.step(h, start + 250), Ok(Some(Click::Hand((405, 277)))));
        assert_eq!(s.step(playing(None), start + 400), Ok(None));
        let mut gaps = 0;
        let mut targets = 0;
        for ms in (416..59_500).step_by(16) {
            let p = (ms % 400 == 0).then_some((442, 265));
            let mut view = playing(p);
            if ms >= 50_400 {
                view.timer = Some(Timer::Single);
            }
            let click = s.step(view, start + ms).unwrap();
            if let Some(p) = p {
                assert_eq!(click, Some(Click::Target(p)));
                targets += 1;
            } else if let Some(c) = click {
                assert_eq!(c, Click::Station);
                assert!(ms >= 56_400);
                gaps += 1;
            }
        }
        assert!(gaps >= 25);
        assert_eq!(s.targets, targets);
        let next = menu(((round + 1) % 6 + 1) as u8);
        assert_eq!(s.step(next, start + 59_888), Ok(None));
        assert_eq!(s.step(next, start + 59_984), Ok(None));
        assert_eq!(s.rounds, round as u32 + 1);
        // One unclear frame during the transition resets the candidate.
        assert_eq!(
            s.step(
                View {
                    leave: true,
                    ..Default::default()
                },
                start + 59_992
            ),
            Ok(None)
        );
    }
}

#[test]
fn persistent_menu_rechecks_after_a_missed_weight_click() {
    let mut lift = Lift::default();
    lift.start(2);
    let mut clicks = vec![];
    for t in (350..7000).step_by(16) {
        match lift.session.step(menu(3), t) {
            Ok(Some(c)) => clicks.push(c),
            Ok(None) => {}
            Err(_) => break,
        }
    }
    assert_eq!(
        clicks,
        vec![Click::Level(3); 3],
        "menu never changed, status {}",
        lift.label()
    );
    assert!(!lift.label().contains("Waiting for hand"));
}

#[test]
#[ignore = "Set LIFT_STUCK to a cropped capture of the weight menu"]
fn replay_lifting_stuck_menu() {
    let buf = frame("LIFT_STUCK", (199, 137));
    let v = Screen::full(&buf).read(false);
    assert_eq!(v.menu, Some(3));
    assert!(v.cash.is_none());
    let mut s = Session::default();
    let mut clicks = vec![];
    for t in (0..7000).step_by(16) {
        match s.step(v, t) {
            Ok(Some(click)) => clicks.push((t, click)),
            Ok(None) => {}
            Err(reason) => {
                assert!(reason.contains("3 tries"));
                break;
            }
        }
        assert_ne!(s.phase, Phase::WaitingHand);
    }
    println!("Persistent menu, no visible cash: {clicks:?}");
    assert_eq!(clicks.len(), 3);
    assert!(clicks.iter().all(|(_, c)| *c == Click::Level(3)));
    assert!(
        clicks
            .windows(2)
            .all(|p| p[1].0 - p[0].0 >= WEIGHT_RECHECK_MS)
    );
}

fn sample_cash(dollars: &str) -> Cash {
    let mut frame = vec![0u8; 800 * 599 * 4];
    let color = 0x3ae11d;
    rect(&mut frame, 151, 133, 1, 12, color);
    rect(&mut frame, 149, 137, 1, 1, color);
    rect(&mut frame, 154, 141, 1, 1, color);
    let mut x = 156;
    for c in dollars.chars() {
        if c == '.' {
            rect(&mut frame, x, 142, 1, 2, color);
            x += 3;
        } else {
            rect(&mut frame, x, 135, 3, 1, color);
            rect(&mut frame, x + 2, 135, 1, 9, color);
            if c != '1' {
                rect(&mut frame, x + 5, 135, 1, 9, color);
            }
            x += if c == '1' { 6 } else { 8 };
        }
    }
    Screen::full(&frame).cash().unwrap()
}
#[test]
fn short_balance_stops_before_paid_selection_and_change_blocks_retries() {
    for text in ["0", "0.62", "9", "12.34", "99", "99.99"] {
        let cash = sample_cash(text);
        assert!(cash.short(), "{text}");
        let mut s = Session::default();
        let v = View {
            cash: Some(cash),
            ..menu(3)
        };
        assert_eq!(s.step(v, 0), Ok(None));
        assert!(s.step(v, 16).unwrap_err().contains("$100"));
    }
    for text in ["100", "100.00", "111", "2831350.62"] {
        assert!(!sample_cash(text).short(), "{text}");
    }
    let mut s = Session::default();
    let v = View {
        cash: Some(sample_cash("200")),
        ..menu(3)
    };
    assert_eq!(s.step(v, 0), Ok(None));
    assert_eq!(s.step(v, 16), Ok(Some(Click::Level(3))));
    let changed = View {
        cash: Some(sample_cash("0.62")),
        ..v
    };
    for t in (32..5000).step_by(16) {
        assert_eq!(s.step(changed, t), Ok(None));
    }
    assert!(s.paid);
    let h = View {
        hand: Some((386, 254)),
        ..Default::default()
    };
    assert_eq!(s.step(h, 5020), Ok(Some(Click::Hand((386, 254)))));
}

#[test]
fn chosen_weight_stays_selected_on_retries_and_across_rounds() {
    for available in 0..=6 {
        for chosen in 0..=6 {
            let options = Options {
                level: chosen,
                protein: false,
            };
            let mut s = Session {
                options,
                ..Default::default()
            };
            let scene = menu(available);
            assert_eq!(s.step(scene, 0), Ok(None));
            let first = s.step(scene, 16);
            if chosen > available || available == 0 {
                assert!(first.is_err());
                continue;
            }
            let level = if chosen == 0 { available } else { chosen };
            assert_eq!(first, Ok(Some(Click::Level(level))));
            assert_eq!(s.step(scene, 1000), Ok(None));
            assert_eq!(s.step(scene, 1200), first);
            assert_eq!(s.step(playing(None), 1800), Ok(None));
            let finish = View {
                timer: Some(Timer::Single),
                ..playing(None)
            };
            assert_eq!(s.step(finish, 58_000), Ok(Some(Click::Station)));
            assert_eq!(s.step(menu(6), 61_000), Ok(None));
            assert_eq!(s.step(menu(6), 61_120), Ok(None));
            let next = if chosen == 0 { 6 } else { chosen };
            assert_eq!(s.step(menu(6), 61_136), Ok(Some(Click::Level(next))));
        }
    }
}
#[test]
fn separate_station_settings_survive_a_restart() {
    let path = std::env::temp_dir().join(format!(
        "mighty-rust-lifts-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&path).unwrap();
    let mut l = Lift::load(path.clone());
    assert_eq!(l.options(2), Options::default());
    l.configure(2, Some(2));
    l.configure(2, None);
    l.configure(3, Some(5));
    let mut reopened = Lift::load(path.clone());
    assert_eq!(
        reopened.options(2),
        Options {
            level: 2,
            protein: true
        }
    );
    assert_eq!(
        reopened.options(3),
        Options {
            level: 5,
            protein: false
        }
    );
    reopened.start(2);
    assert_eq!(reopened.session.options.level, 2);
    reopened.stop("Stopped");
    reopened.configure(2, Some(0));
    assert_eq!(
        Lift::load(path.clone()).options(2),
        Options {
            level: 0,
            protein: true
        }
    );
    std::fs::remove_file(path.join("lifting.txt")).unwrap();
    std::fs::remove_dir(path).unwrap();
}

#[test]
fn retry_visible_markers_fast_without_double_counting() {
    let mut s = Session::default();
    let c = (360, 261);
    let v = playing(Some(c));
    assert_eq!(s.step(v, 0), Ok(Some(Click::Target(c))));
    assert_eq!(s.step(v, 8), Ok(None));
    assert_eq!(s.step(v, 48), Ok(Some(Click::Target(c))));
    assert_eq!(s.targets, 1);
    let next = (478, 325);
    assert_eq!(
        s.step(playing(Some(next)), 56),
        Ok(Some(Click::Target(next)))
    );
    assert_eq!(s.targets, 2);
}

#[test]
fn catch_the_growing_target_before_full_size() {
    let mut buf = with_leave();
    circle(&mut buf, (442, 265), 8, true);
    close_to(Screen::full(&buf).read(true).target, (442, 265));
}

#[test]
fn promptly_retry_green_hand() {
    let h = View {
        hand: Some((386, 254)),
        ..Default::default()
    };
    let mut s = Session::default();
    assert_eq!(s.step(h, 100), Ok(Some(Click::Hand((386, 254)))));
    assert_eq!(s.step(h, 120), Ok(None));
    assert_eq!(s.step(h, 260), Ok(Some(Click::Hand((386, 254)))));
}

#[test]
fn new_ring_beats_the_last_one_without_bouncing_between_old_and_new() {
    let mut buf = with_leave();
    let old = (260, 184);
    let next = (510, 365);
    let mut s = Session::default();
    circle(&mut buf, old, 16, true);
    let v = s.read(&Screen::full(&buf), 0);
    close_to(v.target, old);
    assert!(matches!(s.step(v, 0), Ok(Some(Click::Target(_)))));
    circle(&mut buf, next, 10, true);
    for t in [8, 16, 24, 32] {
        let v = s.read(&Screen::full(&buf), t);
        close_to(v.target, next);
        let c = s.step(v, t).unwrap();
        if t == 8 {
            assert!(matches!(c, Some(Click::Target(_))));
        } else {
            assert_eq!(c, None);
        }
    }
    assert_eq!(s.targets, 2);
}

#[test]
#[ignore = "Read-only timing sample. Requires the 800 by 599 Roblox client."]
fn profile_lift_window_read_only() {
    use std::thread::sleep;
    use std::time::Duration;
    let game = crate::find_player();
    if game.is_null()
        || !dimensions(game).is_ok_and(|size| size.0 == FALLBACK)
        || unsafe { IsIconic(game) } != 0
    {
        println!("No visible 800 by 599 client. No live samples.");
        return;
    }
    let mut capture = Capture::default();
    println!("Roblox foreground {}", unsafe {
        GetForegroundWindow() == game
    });
    for (method, area) in [
        ("BitBlt full", Area::CLIENT),
        ("BitBlt center", vision::CROP),
        ("PrintWindow", Area::CLIENT),
    ] {
        let mut times = Vec::new();
        let mut recognized = 0;
        let mut hud = 0;
        for _ in 0..45 {
            let start = Instant::now();
            let Some(pixels) = (if method != "PrintWindow" {
                capture.client_region(game, area)
            } else {
                capture.exact_frame(game)
            }) else {
                break;
            };
            let screen = Screen::new(pixels, area);
            let v = black_box(screen.read(true));
            hud += u32::from(black_box(screen.hunger()).is_some());
            recognized += u32::from(
                v.menu.is_some() || v.hand.is_some() || v.target.is_some() || v.timer.is_some(),
            );
            times.push(start.elapsed().as_micros());
            sleep(Duration::from_millis(8).saturating_sub(start.elapsed()));
        }
        times.sort_unstable();
        if !times.is_empty() {
            println!(
                "Method={method}, {} captures, {hud} HUDs, {} lifting frames, capture + search median {}us p95 {}us",
                times.len(),
                recognized,
                times[times.len() / 2],
                times[times.len() * 95 / 100]
            );
        }
    }
}

#[test]
fn no_focus_grace_once_station_or_weight_inputs_begin() {
    let mut l = Lift::default();
    l.start(3);
    assert!(l.starting());
    assert_eq!(
        l.session.step(View::default(), 60),
        Ok(Some(Click::Station))
    );
    assert!(!l.starting());
    l.start(2);
    l.session.step(menu(3), 50).unwrap();
    assert_eq!(l.session.step(menu(3), 58), Ok(Some(Click::Level(3))));
    assert!(!l.starting());
}

#[test]
#[ignore = "Local LIFT_PLAY and LIFT_HAND capture benchmarks, no inputs"]
fn benchmark_search_lift() {
    let play = frame("LIFT_PLAY", (-1, -31));
    let hand = frame("LIFT_HAND", (239, 165));
    let blank = with_leave();
    let previous = Screen::full(&play).read(true).target.unwrap();
    for (label, buf, active, prior) in [
        ("new", &play, true, None),
        ("repeat", &play, true, Some(previous)),
        ("idle", &blank, true, None),
        ("hand", &hand, false, None),
    ] {
        let mut times = [0; 7];
        for time in &mut times {
            let start = Instant::now();
            for _ in 0..400 {
                let screen = Screen::full(black_box(buf));
                black_box(if active {
                    screen.read_playing(prior, None)
                } else {
                    screen.read(false)
                });
            }
            *time = start.elapsed().as_nanos() / 400;
        }
        times.sort_unstable();
        println!("Lift {label} median {} ns/read", times[3]);
    }
}

#[test]
#[ignore = "Read-only timing, requires visible 800 by 599 Roblox client"]
fn profile_desktop_read_only() {
    use crate::recording::capture::visible_origin;
    use std::{thread::sleep, time::Duration};
    let game = crate::find_player();
    let start = Instant::now();
    let Some(_) = visible_origin(game, Area::CLIENT) else {
        println!("Roblox not foreground, skipped");
        return;
    };
    let mut stream = desktop::Stream::default();
    stream.prepare(game);
    while matches!(stream, desktop::Stream::Opening(_)) && start.elapsed() < Duration::from_secs(3)
    {
        sleep(Duration::from_millis(4));
        stream.prepare(game);
    }
    let desktop::Stream::Active(mut dx) = stream else {
        println!("DXGI unavailable");
        return;
    };
    println!("DXGI background setup {:?}", start.elapsed());
    for (area, interval) in [
        (vision::CROP, 8),
        (vision::CROP, 4),
        (Area::CLIENT, 4),
        (crate::combat::STAMINA_AREA, 25),
    ] {
        let mut times = Vec::new();
        let mut ages = Vec::new();
        let mut hud = 0;
        let mut changed = 0;
        let mut old = None;
        let start = Instant::now();
        let polls = if interval == 4 {
            220
        } else if interval == 8 {
            110
        } else {
            32
        };
        for _ in 0..polls {
            let tick = Instant::now();
            match dx.read(game, area) {
                Some(desktop::Sample::Pixels(p)) => {
                    if area == crate::combat::STAMINA_AREA {
                        hud += u32::from(crate::combat::stamina_strip(p).is_some());
                    } else {
                        let screen = Screen::new(p, area);
                        black_box(screen.read(true));
                        hud += u32::from(screen.hunger().is_some());
                    }
                    times.push(tick.elapsed().as_micros());
                    let tag = p
                        .iter()
                        .step_by(1009)
                        .fold(1u64, |a, &b| a.wrapping_mul(31).wrapping_add(b as u64));
                    changed += u32::from(old != Some(tag));
                    old = Some(tag);
                    ages.push(dx.age_us());
                }
                Some(desktop::Sample::Unchanged) => {}
                None => {
                    println!("DXGI unavailable during capture");
                    return;
                }
            }
            sleep(Duration::from_millis(interval).saturating_sub(tick.elapsed()));
        }
        times.sort_unstable();
        ages.sort_unstable();
        println!(
            "DXGI {}x{} {interval}ms: {} frames / {polls} polls in {:?}, {hud} readable HUDs, {changed} changes",
            area.w,
            area.h,
            times.len(),
            start.elapsed()
        );
        if !times.is_empty() {
            println!(
                "DXGI capture + search median {}us p95 {}us, frame age median {}us p95 {}us",
                times[times.len() / 2],
                times[times.len() * 95 / 100],
                ages[ages.len() / 2],
                ages[ages.len() * 95 / 100]
            );
        }
    }
}

fn cropped(full: &[u8]) -> Vec<u8> {
    let a = vision::CROP;
    (a.y..a.y + a.h)
        .flat_map(|y| {
            let offset = ((800 * y + a.x) * 4) as usize;
            full[offset..offset + a.w as usize * 4].iter().copied()
        })
        .collect()
}

#[test]
fn cropped_frames_keep_client_coordinates_and_all_hud_guards() {
    let mut buf = with_leave();
    rect(&mut buf, 380, 456, 40, 4, 0x42ff81);
    rect(&mut buf, 380, 477, 40, 4, 0x42ff81);
    rect(&mut buf, 10, 134, 125, 5, 0x464646);
    rect(&mut buf, 10, 134, 70, 5, 0xe2c349);
    for pos in [(232, 157), (232, 416), (571, 157), (571, 416), (398, 265)] {
        for r in [8, 16, 20] {
            circle(&mut buf, pos, r, true);
            let bytes = cropped(&buf);
            let screen = Screen::new(&bytes, vision::CROP);
            let v = screen.read(true);
            assert!(v.leave);
            assert_eq!(v.timer, Some(Timer::Double));
            assert_eq!(screen.hunger(), Some(56));
            close_to(v.target, pos);
            rect(&mut buf, pos.0 - 28, pos.1 - 28, 57, 57, 0);
        }
    }
    let data = cropped(&buf);
    assert_eq!(Screen::new(&data, vision::CROP).read(true).target, None);
}

#[test]
fn first_frame_combat_and_outer_targets_always_get_wide_scans() {
    let mut lift = Lift::default();
    lift.start(2);
    lift.session.step(playing(None), 0).unwrap();
    assert_eq!(lift.scan_area(0, false), Area::CLIENT);
    lift.next_wide = WIDE_INTERVAL_MS;
    assert_eq!(lift.scan_area(8, false), vision::CROP);
    assert_eq!(lift.scan_area(16, true), Area::CLIENT);
    assert_eq!(lift.scan_area(24, false), Area::CLIENT);
    for pos in [(69, 65), (702, 140), (562, 518), (120, 316)] {
        let mut buf = with_leave();
        circle(&mut buf, pos, 12, true);
        let data = cropped(&buf);
        assert_eq!(Screen::new(&data, vision::CROP).read(true).target, None);
        let mut v = Screen::full(&buf).read(true);
        close_to(v.target, pos);
        v.timer = Some(Timer::Double);
        lift.session.step(v, 12).unwrap();
        assert_eq!(lift.scan_area(16, false), Area::CLIENT);
    }
    lift.stop("Test complete");
    lift.start(3);
    assert_eq!(lift.next_wide, 0);
}

#[test]
fn wide_scan_prefers_a_new_edge_circle_over_a_center_retry() {
    let mut buf = with_leave();
    let old = (385, 308);
    let edge = (691, 495);
    circle(&mut buf, old, 14, true);
    circle(&mut buf, edge, 13, true);
    close_to(
        Screen::full(&buf).read_playing(Some(old), None).target,
        edge,
    );
}

#[test]
#[ignore = "Set LIFT_PLAY for local crop replay"]
fn replay_lifting_crop() {
    let buf = frame("LIFT_PLAY", (-1, -31));
    let bytes = cropped(&buf);
    let screen = Screen::new(&bytes, vision::CROP);
    let v = screen.read(true);
    assert_eq!(screen.hunger(), Some(58));
    assert_eq!(v.timer, Some(Timer::Double));
    assert!(v.leave);
    close_to(v.target, (440, 265));
    let mut s = Session::default();
    s.step(Screen::full(&buf).read(false), 0).unwrap();
    assert_eq!(s.phase, Phase::Playing);
    let start = Instant::now();
    for i in 1..=1000 {
        let screen = Screen::new(black_box(&bytes), vision::CROP);
        let v = s.read(&screen, i * 8);
        black_box(screen.hunger());
        black_box(s.step(v, i * 8)).unwrap();
    }
    assert_eq!(s.targets, 1);
    println!(
        "Mean repeated cropped frame including hunger + action decision: {:?}",
        start.elapsed() / 1000
    );
}

#[test]
fn timed_disc_clicks_immediately_even_without_the_animated_outer_ring() {
    for (pos, r) in [((352, 265), 16), ((446, 328), 15), ((361, 360), 8)] {
        let mut buf = with_leave();
        rect(&mut buf, 380, 456, 40, 4, 0x42ff81);
        rect(&mut buf, 380, 477, 40, 4, 0x42ff81);
        circle(&mut buf, pos, r, false);
        let data = cropped(&buf);
        let mut s = Session::default();
        s.step(playing(None), 0).unwrap();
        let view = s.read(&Screen::new(&data, vision::CROP), 4);
        close_to(view.target, pos);
        assert!(matches!(s.step(view, 4), Ok(Some(Click::Target(_)))));
        assert_eq!(s.step(view, 8), Ok(None));
    }
}

#[test]
fn bright_square_does_not_replace_a_button() {
    let mut buf = with_leave();
    rect(&mut buf, 380, 456, 40, 4, 0x42ff81);
    rect(&mut buf, 380, 477, 40, 4, 0x42ff81);
    rect(&mut buf, 380, 285, 32, 32, 0xb4b142);
    assert_eq!(Screen::full(&buf).read(true).target, None);
}

#[test]
#[ignore = "Set BENCH_BOARDS to the timed trial's board crops"]
fn replay_bench_onset() {
    let mut buf = with_leave();
    rect(&mut buf, 380, 456, 40, 4, 0x42ff81);
    rect(&mut buf, 380, 477, 40, 4, 0x42ff81);
    let mut targets = 0;
    for item in std::fs::read_dir(std::env::var("BENCH_BOARDS").unwrap()).unwrap() {
        let file = item.unwrap().path();
        if file.extension().is_none_or(|x| x != "png") {
            continue;
        }
        let img = image::open(&file).unwrap().into_rgb8();
        let mut mass = 0;
        for (x, y, pixel) in img.enumerate_pixels() {
            let [r, g, b] = pixel.0;
            let i = ((y + 144) * 800 + x + 176) as usize * 4;
            buf[i..i + 4].copy_from_slice(&[b, g, r, 255]);
            if r >= 126
                && g >= 120
                && r.abs_diff(g) <= 23
                && r.saturating_sub(b) > 66
                && g.saturating_sub(b) > 60
            {
                mass += 1;
            }
        }
        let v = Screen::full(&buf).read(true);
        if v.target.is_some() {
            targets += 1;
        }
        if mass > 350 || v.target.is_some() {
            println!("{:?} {:?} {mass}", file.file_name(), v.target);
        }
        if mass > 450 {
            assert!(v.target.is_some(), "{file:?}");
        }
        if mass < 80 {
            assert!(v.target.is_none(), "{file:?}");
        }
    }
    println!("Detected on {targets} board frames");
}

#[test]
fn no_restart_or_paid_weight_until_the_blue_bar_finishes_refilling() {
    for mode in [2, 3] {
        let mut lift = Lift::default();
        lift.start(mode);
        let p = (400, 228);
        let mut late = View {
            timer: Some(Timer::Single),
            stamina: Some(176),
            ..playing(None)
        };
        assert_eq!(lift.session.step(playing(None), 0), Ok(None));
        assert_eq!(lift.session.step(late, 52_000), Ok(None));
        late.target = Some(p);
        assert_eq!(lift.session.step(late, 58_000), Ok(Some(Click::Target(p))));
        late.target = None;
        assert_eq!(lift.session.step(late, 58_100), Ok(None));
        assert!(lift.session.late);
        let empty = View {
            stamina: Some(180),
            ..Default::default()
        };
        assert_eq!(lift.session.step(empty, 59_000), Ok(None));
        assert_eq!(lift.session.step(empty, 59_100), Ok(None));
        assert_eq!(lift.session.rounds, 1);
        assert_eq!(lift.session.tries, 0);
        assert_eq!(lift.label(), "Refilling stamina  ·  77%");
        assert_eq!(lift.interval_ms(), Some(60));
        for value in [None, Some(210), Some(230), Some(231)] {
            let waiting = View {
                stamina: value,
                ..Default::default()
            };
            assert_eq!(lift.session.step(waiting, 70_000), Ok(None));
            assert_eq!(lift.session.tries, 0);
        }
        let full = View {
            stamina: Some(232),
            ..Default::default()
        };
        assert_eq!(lift.session.step(full, 80_000), Ok(Some(Click::Station)));
        assert_eq!(lift.interval_ms(), Some(8));
        assert_eq!(lift.session.step(menu(3), 80_100), Ok(None));
        let partial = View {
            stamina: Some(231),
            ..menu(3)
        };
        assert_eq!(lift.session.step(partial, 80_120), Ok(None));
        assert_eq!(lift.session.step(menu(3), 80_200), Ok(None));
        assert_eq!(
            lift.session.step(menu(3), 80_220),
            Ok(Some(Click::Level(3)))
        );
        assert!(lift.session.wait_for_refill(partial, 80_250));
        assert!(!lift.session.wait_for_refill(menu(3), 80_310));
    }
}

#[test]
fn refill_allows_auto_eat_only_off_the_station() {
    let mut s = Session {
        rounds: 1,
        due: 100,
        ..Default::default()
    };
    let resting = View {
        stamina: Some(120),
        ..Default::default()
    };
    assert_eq!(s.step(resting, 50), Ok(None));
    assert!(!s.can_eat_while_recovering(resting, 50));
    assert!(s.can_eat_while_recovering(resting, 100));
    assert!(!s.can_eat_while_recovering(menu(3), 100));
    assert!(!s.can_eat_while_recovering(
        View {
            hand: Some((400, 272)),
            ..resting
        },
        100
    ));
    assert_eq!(s.tries, 0);
    assert_eq!(
        s.step(playing(Some((406, 230))), 110),
        Ok(Some(Click::Target((406, 230))))
    );
    assert!(!s.can_eat_while_recovering(resting, 120));
}

#[test]
fn automatic_reentry_waits_in_an_already_open_menu_and_rechecks_retries() {
    let mut s = Session {
        rounds: 1,
        ..Default::default()
    };
    let hidden = View {
        stamina: None,
        ..menu(3)
    };
    for t in (0..60_000).step_by(60) {
        assert_eq!(s.step(hidden, t), Ok(None));
    }
    assert_eq!(s.tries, 0);
    assert_eq!(s.step(menu(3), 60_000), Ok(None));
    assert_eq!(s.step(menu(3), 60_060), Ok(Some(Click::Level(3))));
    for t in (60_080..80_000).step_by(60) {
        assert_eq!(s.step(hidden, t), Ok(None));
    }
    assert_eq!(s.tries, 1);
    assert_eq!(s.step(menu(3), 80_000), Ok(None));
    assert_eq!(s.step(menu(3), 80_020), Ok(Some(Click::Level(3))));
}
#[test]
fn cropped_late_frames_reject_a_bar_one_pixel_short_or_hidden() {
    let mut buf = with_leave();
    rect(&mut buf, 390, 456, 20, 25, 0x42ff81);
    for amount in [0, 125, 230, 231, 232] {
        rect(&mut buf, 18, 121, 232, 5, 0x434343);
        rect(&mut buf, 18, 121, amount, 5, 0x53b8ea);
        let data = cropped(&buf);
        let v = Screen::new(&data, vision::CROP).read(true);
        assert_eq!(v.stamina, Some(amount as u8));
        assert_eq!(v.full_stamina(), amount == 232);
    }
    rect(&mut buf, 18, 121, 232, 4, 0);
    let data = cropped(&buf);
    assert!(!Screen::new(&data, vision::CROP).read(true).full_stamina());
}
