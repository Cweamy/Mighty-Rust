// Read-only preview. No overlay, Stats, input dispatch or game window changes.
use crate::{combat, dimensions, eat, find_player, stats::MODES};
use std::{
    io,
    path::PathBuf,
    thread::sleep,
    time::{Duration, Instant},
};

fn parse(args: &[String]) -> io::Result<(usize, bool)> {
    let usage = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Usage: --dry-run [1-7] [--once]",
        )
    };
    if args.first().map(String::as_str) != Some("--dry-run") {
        return Err(usage());
    }
    let once = args.last().is_some_and(|s| s == "--once");
    let mode = match &args[1..args.len() - usize::from(once)] {
        [] => 1,
        [s] => s.parse::<usize>().map_err(|_| usage())?,
        _ => return Err(usage()),
    };
    if !(1..=MODES.len()).contains(&mode) {
        return Err(usage());
    }
    Ok((mode - 1, once))
}

fn food(view: &eat::vision::View, mode: usize, config: eat::Config) -> String {
    let slot = |n: usize| (n + 1) % 10;
    let equipped = view
        .equipped()
        .map_or("none".to_owned(), |n| slot(n).to_string());
    let action = if view.inventory {
        format!(
            "Inventory open, {} x8/x12 stacks, empty slot: {}",
            view.stacks.len(),
            view.destination(mode)
                .map_or("none".to_owned(), |n| slot(n).to_string())
        )
    } else if view.percent > config.low {
        "Above trigger, wait".into()
    } else if let Some(i) = view.equipped() {
        if i >= eat::first_slot(mode) && view.slots[i].stack {
            format!("Would eat from slot {} until {}%", slot(i), config.high)
        } else {
            format!("Would unequip {}", slot(i))
        }
    } else if let Some(i) = view.food(mode) {
        format!("Would select food slot {}", slot(i))
    } else {
        format!("Would open inventory with {}", config.key_name())
    };
    format!(
        "Food {}% | Equipped: {} | {}",
        view.percent, equipped, action
    )
}

pub fn run(args: &[String]) -> io::Result<()> {
    let (mode, once) = parse(args)?;
    let cfg = eat::AutoEat::load()?.config;
    let dir =
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("MightyRust");
    let lifting = crate::lift::Options::load(&dir);
    let supplement = match mode {
        0 if crate::strike::Strike::load(dir.clone()).features()[1] => {
            Some(eat::supplement::Kind::Scalar)
        }
        2 | 3 if lifting[mode - 2].protein => Some(eat::supplement::Kind::Protein),
        _ => None,
    };
    let first = eat::food_start(mode, supplement.is_some());
    let treadmill = crate::treadmill::profiles(&dir);
    let solo = (mode == crate::solo::MODE).then(|| crate::solo::Solo::load(dir.clone()));
    let combat_cfg = combat::Combat::load(dir).cfg;
    let mut walking = false;
    let mut detector = combat::Detector::default();
    println!(
        "DRY RUN  |  {}  |  No inputs, no disconnects, no stats writes",
        MODES[mode]
    );
    if matches!(mode, 5 | 6) {
        println!("Treadmill mode  |  {}", treadmill[mode - 5].1.label());
    }
    println!("If the live macro is running separately, press a key to stop it first.");
    println!(
        "Food slots {}-0, trigger {}%, target {}%. Auto Eat saved: {}. Preview assumes enabled.",
        first + 1,
        cfg.low,
        cfg.high,
        cfg.enabled[mode]
    );
    if let Some(solo) = &solo {
        println!(
            "Slot 1 | Buy spot {:?} | Combat response off | Ctrl+C stops this preview.",
            solo.spot
        );
    } else {
        println!(
            "Escape {}% ({}), critical {}% ({}). Ctrl+C stops this preview.",
            combat_cfg.run_hp,
            combat_cfg.escape,
            combat_cfg.log_hp,
            combat_cfg.log.label()
        );
    }
    let start = Instant::now();
    let mut last = String::new();
    let mut last_print = start;
    let mut samples = 0;
    let mut previous = std::ptr::null_mut();
    loop {
        let game = find_player();
        if game != previous {
            detector = combat::Detector::default();
            walking = false;
            previous = game;
        }
        let frame = eat::windows::capture(game);
        let line = if game.is_null() {
            "Waiting for Roblox Player".to_owned()
        } else if let (Some(s), Some(f)) = (&solo, &frame) {
            let food_info = f.read().map_or_else(
                || "Food HUD unavailable".to_owned(),
                |v| {
                    if cfg.enabled[mode] && v.percent <= cfg.low {
                        food(&v, mode, cfg)
                    } else {
                        format!("Food {}% | Slots 2–0", v.percent)
                    }
                },
            );
            format!("{} | {food_info}", s.preview(f, cfg))
        } else if let Some(frame) = frame {
            let reading = combat::detect(&frame);
            let response = detector.update(reading, combat_cfg);
            let health = reading.map_or_else(
                || "HP unavailable".to_owned(),
                |r| format!("HP {}% | Combat: {}", r.hp, r.red),
            );
            let value = combat::stamina(&frame);
            walking = combat::should_walk(walking, value);
            let stamina = value.map_or_else(|| "unavailable".to_owned(), |v| format!("{v}%"));
            let action = match response {
                combat::Response::Run if walking => "Would walk, food paused".into(),
                combat::Response::Run => "Would escape, food paused".into(),
                combat::Response::Stop => "Would stop training and leave Roblox open".into(),
                combat::Response::Close => "Would request Roblox close".into(),
                combat::Response::Normal => frame.read().map_or_else(
                    || "Food HUD unavailable".into(),
                    |mut v| {
                        if supplement.is_some() {
                            v.reserve(first);
                        }
                        food(&v, mode, cfg)
                    },
                ),
            };
            let mut status = format!("{health} | Stamina {stamina} | {action}");
            if let Some(kind) = supplement {
                status.push_str(&kind.preview(&frame));
            }
            if matches!(mode, 2 | 3) {
                status.push_str(" | ");
                status.push_str(&crate::lift::preview(&frame, lifting[mode - 2]));
            } else if matches!(mode, 5 | 6) {
                status.push_str(" | ");
                status.push_str(&crate::treadmill::preview(
                    &frame,
                    mode,
                    treadmill[mode - 5],
                ));
            }
            status
        } else {
            let ((w, h), _) = dimensions(game).unwrap_or_default();
            format!("Capture unavailable ({w} x {h}). Restore Roblox at 800 x 599.")
        };
        if line != last || last_print.elapsed() >= Duration::from_secs(5) || once {
            println!("[{:>4}s] {}", start.elapsed().as_secs(), line);
            last = line;
            last_print = Instant::now();
        }
        samples += 1;
        if once && samples >= 3 {
            return Ok(());
        }
        sleep(Duration::from_millis(if matches!(mode, 5 | 6) {
            45
        } else {
            300
        }));
    }
}
#[test]
fn preview_distinguishes_selected_food_from_a_reserved_slot() {
    let cfg = eat::Config::default();
    let mut v = eat::vision::View {
        slots: vec![
            eat::vision::Slot {
                center: (400, 525),
                selected: false,
                empty: false,
                stack: false,
            };
            2
        ],
        percent: 28,
        ..Default::default()
    };
    v.slots[1].selected = true;
    v.slots[1].stack = true;
    assert!(food(&v, 4, cfg).contains("Would eat from slot 2 until 80%"));
    assert!(food(&v, 1, cfg).contains("Would unequip 2"));
    v.percent = 86;
    assert!(food(&v, 4, cfg).contains("Above trigger"));
}

#[test]
fn reserved_food_preview_follows_real_hotkeys() {
    let cfg = eat::Config::default();
    let slot = eat::vision::Slot {
        center: (400, 525),
        selected: false,
        empty: false,
        stack: true,
    };
    let mut v = eat::vision::View {
        percent: 20,
        slots: vec![slot; 4],
        ..Default::default()
    };
    v.slots[0].selected = true;
    assert!(food(&v, 2, cfg).contains("eat from slot 1"));
    v.reserve(eat::food_start(2, true));
    assert!(food(&v, 2, cfg).contains("select food slot 2"));
    v.slots[1].selected = true;
    v.reserve(eat::food_start(0, true));
    assert!(food(&v, 0, cfg).contains("select food slot 3"));
}

#[test]
fn invalid_options_never_start_live_mode() {
    for arg in ["--dryrun", "--once", "0", "--help"] {
        assert!(parse(&[arg.into()]).is_err());
    }
    assert_eq!(
        parse(&["--dry-run".into(), "--once".into()]).unwrap(),
        (0, true)
    );
    assert!(parse(&["--dry-run".into(), "8".into()]).is_err());
}
