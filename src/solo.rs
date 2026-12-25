//! Solo Durability has its own HP loop. It never invokes the combat detector.
mod health;
mod round;
#[cfg(test)]
mod tests;
mod vision;

use crate::{
    HWND,
    combat::{HEALTH_AREA, health_percent},
    eat::{
        AutoEat, FoodTest,
        vision::{Frame, Point},
        windows::{self, Pending},
    },
    recording::capture::Capture,
    stats::Stats,
};
use health::Meter;
use round::{Command, Phase, Session};
use std::{path::PathBuf, time::Instant};
use vision::{Slot, View};

pub const MODE: usize = 4;

fn pct(width: Option<u8>) -> String {
    width.map_or_else(|| "—".to_owned(), |n| format!("{}%", health_percent(n)))
}

#[derive(Default)]
pub struct Solo {
    path: PathBuf,
    pub spot: Option<Point>,
    pub message: String,
    food_test: Option<FoodTest>,
    pub preview: bool,
    pub eating: bool,
    started: Option<Instant>,
    session: Session,
    pending: Option<Pending>,
    stop_after_release: Option<&'static str>,
    next: u64,
    capture: Capture,
}
impl Solo {
    pub fn load(dir: PathBuf) -> Self {
        let path = dir.join("solo-durability.txt");
        Self {
            spot: crate::shop::load(&path),
            path,
            ..Self::default()
        }
    }
    pub fn save(&mut self, p: Option<Point>) {
        self.message = crate::shop::save(&self.path, &mut self.spot, p).into();
    }
    pub fn running(&self) -> bool {
        self.started.is_some()
    }
    pub fn starting(&self) -> bool {
        self.started.is_some_and(|t| t.elapsed().as_millis() < 350)
            && self.pending.is_none()
            && self.session.phase == Phase::Inspect
    }
    pub fn start(&mut self, preview: bool) {
        self.stop("");
        if preview && self.spot.is_none() {
            self.message = "Set a buy spot first.".into();
            return;
        }
        self.preview = preview;
        if !preview {
            self.session = Session::default();
        }
        self.started = Some(Instant::now());
        self.next = 200;
    }
    pub fn start_food_test(&mut self) {
        self.start(false);
        self.food_test = Some(FoodTest::default());
        self.eating = true;
    }
    pub fn farming(&self) -> bool {
        self.running() && !self.preview && self.food_test.is_none()
    }
    pub(crate) fn stop(&mut self, why: impl Into<String>) {
        self.food_test = None;
        self.started = None;
        self.pending = None;
        self.preview = false;
        self.stop_after_release = None;
        self.eating = false;
        self.message = why.into();
    }
    pub fn cancel(&mut self, game: HWND, focused: bool, stop_tool: bool) {
        if self.stop_after_release.is_some() {
            self.poll(game);
            return;
        }
        if !self.preview && self.session.phase == Phase::Active {
            // On manual stop, toggle off the confirmed active tool before quitting.
            // Never aim at another window or click through an open menu.
            if focused
                && self.session.draining()
                && stop_tool
                && self.pending.is_none()
                && self
                    .read_hp(game)
                    .pixels()
                    .is_some_and(|px| health_percent(px) > 0)
                && let Some(input) = Pending::toggle_tool(game)
            {
                self.pending = Some(input);
                self.stop_after_release = Some("Stopped training. Sent a stop click.");
                return;
            }
            self.stop("Stopped. Check whether the tool is still active.");
        } else {
            self.stop(if focused {
                "Stopped"
            } else {
                "Roblox lost focus. Restart Solo."
            });
        }
    }
    fn read_hp(&mut self, game: HWND) -> Meter {
        if let Some(region) = self.capture.client_region(game, HEALTH_AREA) {
            let hp = vision::hp_strip(region);
            if hp != Meter::Hidden {
                return hp;
            }
        }
        windows::capture(game).map_or(Meter::Hidden, |frame| Meter::read(|x, y| frame.rgb(x, y)))
    }
    pub fn metrics(&self) -> [String; 4] {
        let s = &self.session;
        let peak = s.drain.peak;
        [
            pct(s.hp),
            pct((peak > 0).then_some(peak)),
            pct(s.target),
            s.rounds.to_string(),
        ]
    }
    pub fn labels(&self) -> (String, String) {
        if self.preview {
            return ("Previewing buy spot".into(), "No click ".into());
        }
        let s = &self.session;
        if s.rechecking() {
            return ("Rechecking HP".into(), "Keep the HP bar visible".into());
        }
        let [hp, loss, target, _] = self.metrics();
        let state = match s.phase {
            Phase::Inspect if s.hp.is_some_and(|v| health_percent(v) < 100) => "Healing to full",
            Phase::Inspect => "Checking slot 1",
            Phase::Clearing => "Unequipping",
            Phase::Bought => "Buying tool",
            Phase::Equipping => "Equipping tool",
            Phase::Active if s.draining() => "Training",
            Phase::Active => "Watching HP",
            Phase::Stopping => "Checking recovery",
            Phase::Healing => "Healing to full",
        };
        let detail = if s.draining() {
            format!("−{loss}/tick  ·  Stop ~{target}")
        } else {
            format!("Solo Durability  ·  {} rounds", s.rounds)
        };
        (format!("{state}  ·  {hp} HP"), detail)
    }
    pub fn display_state(&self) -> impl PartialEq + use<> {
        let s = &self.session;
        (
            self.running(),
            self.preview,
            self.eating,
            s.phase,
            s.rechecking(),
            s.hp,
            s.drain.peak,
            s.target,
            s.rounds,
        )
    }
    fn issue(&mut self, input: Option<Pending>, error: &'static str) {
        if input.is_some() {
            self.pending = input;
        } else {
            self.stop(error);
        }
    }
    fn poll(&mut self, game: HWND) -> bool {
        let Some(p) = self.pending.as_mut() else {
            return true;
        };
        match p.poll(game) {
            None => return false,
            Some(false) => {
                self.stop("Input interrupted. Check the tool.");
                return false;
            }
            Some(true) => self.pending = None,
        }
        if let Some(reason) = self.stop_after_release {
            self.stop(reason);
        } else if self.preview {
            self.stop("Preview reached buy spot. No click sent.");
        }
        self.running()
    }
    pub fn tick(&mut self, game: HWND, eat: &mut AutoEat, stats: &mut Stats) {
        let Some(start) = self.started else {
            return;
        };
        if !crate::dimensions(game).is_ok_and(|size| size.0 == crate::FALLBACK) {
            self.stop("Restore Roblox to 800 × 599. Check the tool.");
            return;
        }
        let hungry =
            |v: View| eat.config.enabled[MODE] && v.hunger.is_some_and(|p| p <= eat.config.low);
        if let Some(input) = &self.pending
            && input.ready_to_buy()
        {
            let Some(view) = windows::capture(game).map(|f| View::read(&f)) else {
                self.stop("Could not verify buy spot.");
                return;
            };
            let Some((x, y)) = self.spot else {
                self.stop("Buy spot missing. Purchase cancelled.");
                return;
            };
            let mut aim = windows_sys::Win32::Foundation::POINT { x, y };
            if !Session::safe_to_buy(view, hungry(view))
                || unsafe { windows_sys::Win32::Graphics::Gdi::ClientToScreen(game, &mut aim) == 0 }
                || !input.aimed_at(aim)
            {
                self.stop("Purchase cancelled. HP, slot or window changed.");
                return;
            }
        }
        if !self.poll(game) {
            return;
        }
        let now = start.elapsed().as_millis() as u64;
        if now < self.next {
            return;
        }
        if self.preview {
            let Some(spot) = self.spot else {
                self.stop("Set a buy spot first.");
                return;
            };
            self.issue(
                Pending::buy(game, spot, true),
                "Preview blocked. Check Roblox focus.",
            );
            return;
        }
        // A food-only run must never enter the tool or purchase state machine.
        if self.food_test.is_some() || self.eating {
            let meter = self.read_hp(game);
            match self.session.sample_hp(meter, now) {
                Ok(Some(_)) => self.eat(game, eat, stats),
                Ok(None) => {
                    eat.pause_for_hud();
                    self.next = now + 40;
                }
                Err(reason) => self.stop(reason),
            }
            return;
        }
        let view = if self.session.watching() {
            View {
                hp: self.read_hp(game),
                ..Default::default()
            }
        } else {
            windows::capture(game).map_or_else(View::default, |frame| View::read(&frame))
        };
        let now = start.elapsed().as_millis() as u64;
        let action = self.session.step_checked(view, hungry(view), now, || {
            let frame = windows::capture(game)?;
            Some((
                View::read(&frame),
                crate::combat::stamina_pixels(&frame).is_some(),
            ))
        });
        self.next = now
            + match self.session.phase {
                Phase::Active | Phase::Stopping => 16,
                Phase::Healing => 140,
                _ => 70,
            };
        match action {
            Ok(Some(Command::StopHidden)) => {
                if let Some(input) = Pending::toggle_tool(game) {
                    self.pending = Some(input);
                    self.stop_after_release = Some("HP hidden. Sent a stop click. Check tool.");
                } else {
                    self.stop("HP hidden. Stop the tool manually.");
                }
            }
            Err(reason) => self.stop(reason),
            Ok(None) => {}
            Ok(Some(Command::Eat)) => self.eat(game, eat, stats),
            Ok(Some(Command::Buy)) => {
                let Some(spot) = self.spot else {
                    self.stop("Set the Solo buy spot first.");
                    return;
                };
                self.issue(
                    Pending::buy(game, spot, false),
                    "Buy spot blocked. Check window and mouse.",
                );
            }
            Ok(Some(Command::Key(i))) => self.issue(
                Pending::key(game, u16::from(b"1234567890"[i])),
                "Slot key blocked.",
            ),
            Ok(Some(Command::Start)) => self.issue(
                Pending::toggle_tool(game),
                "Start click blocked. Check Roblox focus.",
            ),
            Ok(Some(Command::Stop)) => self.issue(
                Pending::toggle_tool(game),
                "Stop click blocked. Stop the tool manually.",
            ),
        }
    }
    fn eat(&mut self, game: HWND, eat: &mut AutoEat, stats: &mut Stats) {
        eat.tick_with_report(game, stats, Some(MODE), self.food_test.as_mut());
        if let Some(reason) = eat.stop_reason() {
            self.stop(reason);
        } else {
            self.eating = eat.busy();
            if !self.eating
                && let Some(report) = &self.food_test
            {
                self.stop(report.result(eat));
            }
        }
    }

    pub fn preview(&self, frame: &Frame, config: crate::eat::Config) -> String {
        let v = View::read(frame);
        let action = match (v.hp.pixels(), v.slot) {
            (None, _) if v.hp == Meter::Red => "Red HP bar, would stop",
            (None, _) => "HP unreadable",
            (Some(px), _) if health_percent(px) == 0 => "Zero HP, would stop",
            (_, Slot::Inventory) => "Close inventory",
            (_, Slot::Other) => "Slot 1 is occupied",
            (_, Slot::Misplaced) => "Move Solo Durability to slot 1",
            (_, Slot::Unreadable) => "Cannot verify hotbar",
            _ if v.hunger.is_none() => "Cannot verify hunger",
            _ if config.enabled[MODE] && v.hunger.is_some_and(|p| p <= config.low) => {
                "Low hunger, would eat from slots 2–0"
            }
            (Some(px), _) if health_percent(px) < 100 => "Wait for full HP",
            (_, Slot::Tool) if v.equipped == Some(0) => "Solo tool equipped, would click once",
            (_, Slot::Tool) => "Solo tool found, would press 1",
            (_, Slot::Empty) if self.spot.is_none() => "Set Solo buy spot",
            (_, Slot::Empty) if v.equipped.is_some() => "Would unequip before buying",
            (_, Slot::Empty) => "Slot 1 empty, would buy once",
        };
        format!("HP {} | {action}", pct(v.hp.pixels()))
    }
}
