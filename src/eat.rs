pub(crate) mod supplement;
pub(crate) mod vision;
pub(crate) mod windows;
use crate::{HWND, stats::Stats};
use std::{
    io,
    path::PathBuf,
    time::{Duration, Instant},
};
use vision::{Point, View};

pub fn first_slot(mode: usize) -> usize {
    [1, 2, 0, 0, 1, 0, 0][mode]
}
pub(crate) fn food_start(mode: usize, protected: bool) -> usize {
    first_slot(mode) + usize::from(protected && matches!(mode, 0 | 2 | 3))
}

fn digit(slot: usize) -> u16 {
    u16::from(b"1234567890"[slot])
}

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub enabled: [bool; 7],
    pub low: u8,
    pub high: u8,
    pub key: u16,
    pub stop_key: Option<u16>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: [true; 7],
            low: 30,
            high: 80,
            key: 0xc0,
            stop_key: Some(0x20),
        }
    }
}
impl Config {
    pub fn resets_both(self, high: bool) -> bool {
        let d = Self::default();
        if high {
            self.low >= d.high
        } else {
            self.high <= d.low
        }
    }
    pub fn reset(&mut self, high: bool) {
        let d = Self::default();
        let both = self.resets_both(high);
        if high || both {
            self.high = d.high;
        }
        if !high || both {
            self.low = d.low;
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        let mut tokens = raw.split_whitespace();
        let low = tokens.next()?.parse::<u8>().ok()?;
        let high = tokens.next()?.parse::<u8>().ok()?;
        let key = tokens.next()?.parse::<u16>().ok()?;
        let mask = tokens.next()?.parse::<u8>().ok()?;
        if low >= high || high > 100 || !allowed(key) {
            return None;
        }
        Some(Self {
            low,
            high,
            key,
            stop_key: match tokens.next() {
                Some("any") => None,
                Some(k) if k.parse().is_ok_and(Self::can_stop) => k.parse().ok(),
                _ => Self::default().stop_key,
            },
            enabled: std::array::from_fn(|i| mask & (1 << i) != 0),
        })
    }
    fn encode(&self) -> String {
        let mask = self
            .enabled
            .iter()
            .enumerate()
            .fold(0u8, |mask, (i, &on)| mask | ((on as u8) << i));
        format!(
            "{} {} {} {} {}",
            self.low,
            self.high,
            self.key,
            mask,
            self.stop_key
                .map_or_else(|| "any".into(), |k| k.to_string())
        )
    }
    pub fn can_stop(k: u16) -> bool {
        allowed(k) || matches!(k,0x30..=0x39|0x70..=0x87|0x2d|0x2e|0x24|0x23)
    }
    pub fn stop_name(&self) -> String {
        match self.stop_key {
            None => "Any key".into(),
            Some(k @ 0x70..=0x87) => format!("F{}", k - 0x6f),
            Some(0x2d) => "Insert".into(),
            Some(0x2e) => "Delete".into(),
            Some(0x24) => "Home".into(),
            Some(0x23) => "End".into(),
            Some(key) => Self { key, ..*self }.key_name(),
        }
    }
    pub fn key_name(&self) -> String {
        match self.key {
            0xc0 => "`".into(),
            0xde => "'".into(),
            0x09 => "Tab".into(),
            0x20 => "Space".into(),
            0xba..=0xbf => [";", "=", ",", "-", ".", "/"][(self.key - 0xba) as usize].into(),
            0xdb..=0xdd => ["[", "\\", "]"][(self.key - 0xdb) as usize].into(),
            v => (v as u8 as char).to_string(),
        }
    }
}
fn allowed(v: u16) -> bool {
    matches!(v,9|32|65..=90|0xba..=0xc0|0xdb..=0xde)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Idle,
    ConfirmLow,
    Clear,
    Open,
    VerifyDrag(usize),
    Refill,
    Close(usize),
    Equip(usize),
    WaitMeal {
        slot: usize,
        before: u8,
    },
    Next,
    Settle(u8),
    Finish,
    Restore(usize),
    Stopped,
}
impl Stage {
    fn after_input_ms(self) -> u64 {
        // The inventory can paint its slots well before the drag handlers
        // accept input. Start looking for *stable* tiles after this grace time.
        if self == Self::Open {
            500
        } else {
            self.poll_ms()
        }
    }
    fn poll_ms(self) -> u64 {
        match self {
            Self::Idle => 600,
            Self::ConfirmLow => 85,
            // A bite holds the mouse for 24 ms. Read the HUD again before
            // every repeat, including the first frame after a confirmed rise.
            Self::WaitMeal { .. } | Self::Settle(_) => 75,
            Self::Open | Self::Refill => 100,
            Self::VerifyDrag(_) | Self::Close(_) => 60,
            _ => 40,
        }
    }
}
#[derive(Debug, PartialEq)]
enum Command {
    Wait,
    Key(u16),
    Drag(Point, Point),
    Eat,
    Count,
    CountAndEat,
}
impl Command {
    fn counts_meal(&self) -> bool {
        matches!(self, Self::Count | Self::CountAndEat)
    }
}

const MEAL_LIMIT: usize = 15;
const MEAL_TIMEOUT: Duration = Duration::from_millis(9600);

#[derive(Default)]
struct Cycle {
    protected: bool,
    stage: Stage,
    tries: usize,
    original: Option<usize>,
    meals: usize,
    meal_started: Option<Instant>,
    last_grid: Option<(usize, Vec<Point>)>,
    stable_scans: u8,
    retried_drop: bool,
    rescanned: bool,
    status: &'static str,
}
impl Cycle {
    fn go(&mut self, stage: Stage, status: &'static str, command: Command) -> Command {
        if !matches!(stage, Stage::VerifyDrag(_)) {
            self.last_grid = None;
        }
        self.stable_scans = 0;
        self.retried_drop = false;
        // The stale-aim budget lasts until the inventory is opened again.
        if stage == Stage::Open {
            self.rescanned = false;
        }
        self.stage = stage;
        self.status = status;
        self.tries = 0;
        command
    }
    fn reject_drag(&mut self, stale: bool) {
        if !stale {
            self.stop("Drag input blocked. Restart training");
        } else if self.rescanned {
            self.stop("Inventory keeps changing. Restart training");
        } else {
            self.rescanned = true;
            self.go(
                Stage::Refill,
                "Inventory changed. Rescanning",
                Command::Wait,
            );
        }
    }
    fn observe_grid(&mut self, slot: usize, stacks: &[Point]) {
        if self
            .last_grid
            .as_ref()
            .is_some_and(|(s, grid)| *s == slot && grid == stacks)
        {
            self.stable_scans = self.stable_scans.saturating_add(1);
        } else {
            self.last_grid = Some((slot, stacks.to_vec()));
            self.stable_scans = 1;
        }
    }
    fn stop(&mut self, why: &'static str) -> Command {
        self.go(Stage::Stopped, why, Command::Wait)
    }
    fn wait(&mut self, limit: usize, why: &'static str) -> Command {
        self.tries += 1;
        // Preserve the previous latency budget (limits were in 400 ms ticks).
        if self.tries as u64 * self.stage.poll_ms() >= limit as u64 * 400 {
            self.stop(why)
        } else {
            Command::Wait
        }
    }
    fn begin_meal(&mut self, slot: usize, before: u8) -> Command {
        self.meal_started = Some(Instant::now());
        self.go(Stage::WaitMeal { slot, before }, "Eating", Command::Eat)
    }
    fn finish(&mut self, v: &View) -> Command {
        if let Some(i) = v.equipped()
            && self.original != Some(i)
        {
            if self.stage == Stage::Finish {
                return self.wait(5, "Could not unequip food");
            }
            return self.go(Stage::Finish, "Unequipping food", Command::Key(digit(i)));
        }
        if let Some(i) = self.original
            && v.equipped() != Some(i)
        {
            if !v
                .slots
                .get(i)
                .is_some_and(|slot| !slot.empty && !slot.stack)
            {
                return self.wait(5, "Original slot not visible");
            }
            return self.go(
                Stage::Restore(i),
                "Equipping original slot",
                Command::Key(digit(i)),
            );
        }
        self.original = None;
        self.meals = 0;
        self.go(Stage::Idle, "Target reached", Command::Wait)
    }
    fn decide(&mut self, v: &View, c: Config, mode: usize) -> Command {
        let mut visible;
        let v = if self.protected {
            visible = v.clone();
            visible.reserve(food_start(mode, true));
            &visible
        } else {
            v
        };
        use Stage::*;
        if self.stage == Stopped {
            return Command::Wait;
        }
        if self.stage == Idle || self.stage == ConfirmLow {
            if v.percent > c.low {
                return self.go(Idle, "Monitoring", Command::Wait);
            }
            if self.stage == Idle {
                return self.go(ConfirmLow, "Checking hunger", Command::Wait);
            }
            if v.inventory {
                return self.stop("Low food. Check open inventory");
            }
            if !self.protected && v.slots.is_empty() && matches!(mode, 0 | 1) {
                return self.wait(5, "Hotbar not detected");
            }
            // reserve() already hid the supplements. In SP restore only the style.
            self.original = v
                .equipped()
                .filter(|&i| !v.slots[i].stack && (!self.protected || mode != 0 || i == 0));
            if let Some(i) = v.equipped()
                && !(i >= first_slot(mode) && v.slots[i].stack)
            {
                return self.go(Clear, "Unequipping", Command::Key(digit(i)));
            }
            self.stage = Next;
        }
        if v.inventory && !matches!(self.stage, Open | Refill | VerifyDrag(_) | Close(_)) {
            return self.stop("Inventory changed");
        }
        match self.stage {
            Restore(i) => {
                if v.equipped() != Some(i) {
                    return self.wait(5, "Original equip not confirmed");
                }
                return self.finish(v);
            }
            Settle(last) => {
                // A single bite can animate through several meter values.
                if v.percent < c.high && v.percent != last {
                    self.stage = Settle(v.percent);
                    return self.wait(6, "Food meter unstable");
                }
                self.stage = Next;
                self.tries = 0;
            }
            WaitMeal { slot, before } => {
                let same_food =
                    slot >= first_slot(mode) && v.equipped() == Some(slot) && v.slots[slot].stack;
                if v.percent > before {
                    self.meals += 1;
                    self.meal_started = None;
                    // Count the rise only once, but send the next click on
                    // that very frame if the same stack remains selected.
                    let cmd = if same_food && v.percent < c.high && self.meals < MEAL_LIMIT {
                        Command::CountAndEat
                    } else {
                        Command::Count
                    };
                    return self.go(Settle(v.percent), "Food confirmed", cmd);
                }
                // A game cooldown can ignore a click. Repeat with fresh HUD
                // evidence, bounded by elapsed time even on slow frames.
                if self
                    .meal_started
                    .is_some_and(|t| t.elapsed() >= MEAL_TIMEOUT)
                    || self.tries >= 96
                {
                    return self.stop("Food meter did not rise");
                }
                self.tries += 1;
                if same_food && v.percent < c.high {
                    return Command::Eat;
                }
                return Command::Wait;
            }
            Finish => return self.finish(v),
            Open | Refill => {
                if !v.inventory {
                    self.stable_scans = 0;
                    return self.wait(6, "Inventory not detected");
                }
                // Opening needs three consecutive matching layouts. After each
                // drop, compare the next scan with the newly compacted grid.
                let dest = v.destination(mode);
                if let Some(i) = dest {
                    self.observe_grid(i, &v.stacks);
                    let required = if self.stage == Open { 3 } else { 2 };
                    if self.stable_scans < required {
                        return self.wait(6, "Inventory unstable");
                    }
                }
                if let (Some(i), Some(&source)) = (dest, v.stacks.first()) {
                    return self.go(
                        VerifyDrag(i),
                        "Moving stack",
                        Command::Drag(source, v.slots[i].center),
                    );
                }
                if let Some(i) = v.food(mode) {
                    return self.go(Close(i), "Closing inventory", Command::Key(c.key));
                }
                if dest.is_none() {
                    return self.stop("No empty food slot");
                }
                return self.wait(3, "No food detected. Restock first");
            }
            VerifyDrag(i) => {
                if !v.inventory || !v.slots.get(i).is_some_and(|s| s.stack) {
                    // One retry only if the exact pre-drag layout persisted.
                    // A changed grid may put a different item under the cursor.
                    let unchanged = v.inventory
                        && v.destination(mode) == Some(i)
                        && self
                            .last_grid
                            .as_ref()
                            .is_some_and(|(slot, grid)| *slot == i && *grid == v.stacks);
                    if !unchanged {
                        self.last_grid = None;
                    } else if !self.retried_drop
                        && self.tries >= 10
                        && let Some(&source) = v.stacks.first()
                    {
                        self.retried_drop = true;
                        self.tries = 0;
                        self.status = "Retrying drop";
                        return Command::Drag(source, v.slots[i].center);
                    }
                    return self.wait(6, "Move not confirmed");
                }
                let Some(next) = v.destination(mode) else {
                    return self.go(
                        Close(v.food(mode).unwrap_or(i)),
                        "Closing inventory",
                        Command::Key(c.key),
                    );
                };
                self.go(Refill, "Scanning remaining food", Command::Wait);
                self.observe_grid(next, &v.stacks);
                return Command::Wait;
            }
            Close(i) => {
                if v.inventory {
                    return self.wait(6, "Close inventory manually");
                }
                if !v.slots.get(i).is_some_and(|s| s.stack) {
                    return self.wait(6, "Food slot not detected");
                }
                self.stage = Next;
            }
            Clear if v.equipped().is_some() => return self.wait(5, "Unequip not confirmed"),
            _ => {}
        }
        if !self.protected && v.slots.is_empty() && matches!(mode, 0 | 1) {
            return self.wait(5, "Hotbar not detected");
        }
        if v.percent >= c.high {
            return self.finish(v);
        }
        if self.meals >= MEAL_LIMIT {
            return self.stop("Meal limit reached");
        }
        if let Equip(i) = self.stage {
            if (self.protected && i < food_start(mode, true))
                || v.equipped() != Some(i)
                || !v.slots[i].stack
            {
                return self.wait(5, "Equip not confirmed");
            }
            return self.begin_meal(i, v.percent);
        }
        if let Some(i) = v.equipped() {
            if i >= first_slot(mode) && v.slots[i].stack {
                return self.begin_meal(i, v.percent);
            }
            return self.go(Clear, "Clearing selection", Command::Key(digit(i)));
        }
        if let Some(i) = v.food(mode) {
            return self.go(Equip(i), "Selecting food", Command::Key(digit(i)));
        }
        self.go(Open, "Opening inventory", Command::Key(c.key))
    }
}

/// A single live food check. Measure from the first drag to the last
/// confirmed destination, including the rescans between moves.
#[derive(Default)]
pub(crate) struct FoodTest {
    start: Option<u8>,
    end: u8,
    first_drag: Option<Instant>,
    elapsed: Duration,
    moved: usize,
    eaten: usize,
}

impl FoodTest {
    fn record(&mut self, percent: u8, before: Stage, after: Stage, cmd: &Command) {
        self.start.get_or_insert(percent);
        self.end = percent;
        if matches!(cmd, Command::Drag(..)) {
            self.first_drag.get_or_insert_with(Instant::now);
        }
        if matches!(before, Stage::VerifyDrag(_))
            && matches!(after, Stage::Refill | Stage::Close(_))
        {
            self.moved += 1;
            self.elapsed = self.first_drag.map_or(Duration::ZERO, |t| t.elapsed());
        }
        if cmd.counts_meal() {
            self.eaten += 1;
        }
    }

    pub(crate) fn result(&self, eat: &AutoEat) -> String {
        let Some(from) = self.start else {
            return eat.status.clone();
        };
        if self.eaten == 0 {
            return format!(
                "Hunger {}%  ·  Eats at {}% or below",
                self.end, eat.config.low
            );
        }
        let mut label = format!("{from}% → {}%  ·  {} eaten", self.end, self.eaten);
        if self.moved != 0 {
            label.push_str(&format!(
                "  ·  {} moved in {:.1} s",
                self.moved,
                self.elapsed.as_secs_f32()
            ));
        }
        label
    }
}

pub struct AutoEat {
    pub config: Config,
    path: PathBuf,
    cycle: Cycle,
    input: Option<windows::Pending>,
    meal_cursor: Option<windows::MealCursor>,
    next: Instant,
    mode: Option<usize>,
    pub binding: bool,
    pub status: String,
}
impl AutoEat {
    pub fn busy(&self) -> bool {
        self.input.is_some()
            || (self.mode.is_some_and(|i| self.config.enabled[i])
                && self.cycle.stage != Stage::Idle)
    }
    pub fn stop_reason(&self) -> Option<&'static str> {
        (self.busy() && self.cycle.stage == Stage::Stopped).then_some(self.cycle.status)
    }
    pub fn load() -> io::Result<Self> {
        let path = PathBuf::from(
            std::env::var_os("LOCALAPPDATA")
                .ok_or_else(|| io::Error::other("Missing local app data"))?,
        )
        .join("MightyRust/auto-eat.txt");
        let config = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| Config::parse(&s))
            .unwrap_or_default();
        Ok(Self {
            config,
            path,
            cycle: Cycle::default(),
            input: None,
            meal_cursor: None,
            next: Instant::now(),
            mode: None,
            binding: false,
            status: String::new(),
        })
    }
    pub fn save(&mut self) {
        self.input = None;
        self.meal_cursor = None;
        self.binding = false;
        self.mode = None;
        self.cycle = Cycle::default();
        self.status.clear();
        if std::fs::write(&self.path, self.config.encode()).is_err() {
            self.status = "Settings could not be saved".into();
        }
    }
    pub fn bind(&mut self, v: u16) {
        if v == 27 {
            self.binding = false;
        } else if allowed(v) {
            self.config.key = v;
            self.save();
        }
    }
    // A missing Solo HP sample pauses food decisions. Drop any pending
    // input to release held keys/buttons, then verify from a fresh HUD.
    pub(crate) fn pause_for_hud(&mut self) {
        self.status.clear();
        self.status.push_str("Rechecking HP");
        self.cycle.last_grid = None;
        if self.input.take().is_some() {
            if matches!(self.cycle.stage, Stage::VerifyDrag(_)) {
                self.cycle
                    .go(Stage::Refill, "Checking inventory", Command::Wait);
            }
            self.schedule();
        }
    }
    pub fn interrupt(&mut self) {
        // Release any held button before restoring the cursor.
        if self.input.take().is_some() {
            self.cycle.stop("Interrupted. Restart training");
            self.status = self.cycle.status.into();
        }
        self.meal_cursor = None;
    }
    fn schedule(&mut self) {
        self.next = Instant::now() + Duration::from_millis(self.cycle.stage.poll_ms());
    }
    pub fn tick(&mut self, game: HWND, stats: &mut Stats, training: Option<usize>) {
        self.tick_with_report(game, stats, training, None);
    }
    pub(crate) fn tick_with_report(
        &mut self,
        game: HWND,
        stats: &mut Stats,
        training: Option<usize>,
        report: Option<&mut FoodTest>,
    ) {
        self.run(game, stats, training, report, false);
    }
    pub(crate) fn tick_training(
        &mut self,
        game: HWND,
        stats: &mut Stats,
        mode: usize,
        protected: bool,
    ) {
        self.run(game, stats, Some(mode), None, protected);
    }
    fn run(
        &mut self,
        game: HWND,
        stats: &mut Stats,
        training: Option<usize>,
        report: Option<&mut FoodTest>,
        protected: bool,
    ) {
        let mode = training.filter(|&i| self.config.enabled[i]);
        if mode != self.mode || self.cycle.protected != protected {
            self.input = None;
            self.meal_cursor = None;
            self.cycle = Cycle {
                protected,
                ..Default::default()
            };
            self.mode = mode;
            self.status.clear();
            self.next = Instant::now();
        }
        let Some(i) = mode else {
            return;
        };
        if self.binding {
            self.interrupt();
        }
        if let Some(input) = &mut self.input {
            // The inventory can compact after aiming in any training mode.
            let aiming = input.aiming_drag();
            // Native failures (including a moved cursor) are never stale scans.
            let mut stale = false;
            let result = if aiming {
                let planned = self.cycle.last_grid.as_ref();
                input.poll_checked(
                    game,
                    Some(|from, to| {
                        let Some((key, grid)) = planned else {
                            return false;
                        };
                        if grid.first() != Some(&from) {
                            return false;
                        }
                        let now = Instant::now();
                        if !windows::ready(game) {
                            return false;
                        }
                        let Some(f) = windows::capture(game) else {
                            return false;
                        };
                        let valid = f.refill_valid(i, protected, *key, from, to);
                        if (protected && !supplement::safe(&f))
                            || now.elapsed() > Duration::from_millis(100)
                        {
                            return false;
                        }
                        stale = !valid;
                        valid
                    }),
                )
            } else {
                input.poll(game)
            };
            if let Some(ok) = result {
                if ok {
                    self.input = None;
                    self.next =
                        Instant::now() + Duration::from_millis(self.cycle.stage.after_input_ms());
                } else if aiming {
                    self.input = None;
                    self.cycle.reject_drag(stale);
                    self.status = self.cycle.status.into();
                    self.schedule();
                } else {
                    self.interrupt();
                }
            }
            return;
        }
        if Instant::now() < self.next || self.cycle.stage == Stage::Stopped {
            return;
        }
        self.schedule();
        if self.binding || !windows::ready(game) {
            self.meal_cursor = None;
            if !matches!(self.cycle.stage, Stage::Idle | Stage::ConfirmLow) {
                self.cycle.stop("Interrupted. Restart training");
                self.status = self.cycle.status.into();
            } else {
                self.status = "Waiting for Roblox focus".into();
            }
            return;
        }
        // Solo may have a completely empty bar after consuming its tool. Keep
        // slot 1 reserved even when we need the inventory for the first food.
        let sampled = Instant::now();
        let Some(v) = windows::capture(game).and_then(|f| {
            let view = f.read()?;
            if protected
                && self.cycle.stage != Stage::Idle
                && (!supplement::safe(&f)
                    || (view.slots.is_empty() && f.possible_hotbar())
                    || view.slots.iter().filter(|s| s.selected).count() > 1
                    || view.slots.iter().enumerate().any(|(key, s)| {
                        s.center.0 >= 0 && !s.empty && f.slot_key(s.center.0) != Some(key)
                    })
                    || sampled.elapsed() > Duration::from_millis(100))
            {
                return None;
            }
            if i == crate::solo::MODE && view.slots.is_empty() && f.possible_hotbar() {
                return None;
            }
            Some(view)
        }) else {
            self.status = if protected {
                "Checking hotbar and HUD"
            } else {
                "Waiting for 800 × 599 game HUD"
            }
            .into();
            self.cycle.last_grid = None;
            if self.cycle.stage != Stage::Idle {
                self.cycle.wait(8, "HUD lost. Restart training");
            }
            return;
        };
        let before = self.cycle.stage;
        let cmd = self.cycle.decide(&v, self.config, i);
        if let Some(report) = report {
            report.record(v.percent, before, self.cycle.stage, &cmd);
        }
        if !matches!(self.cycle.stage, Stage::WaitMeal { .. } | Stage::Settle(_)) {
            self.meal_cursor = None;
        }
        let count = cmd.counts_meal();
        let ok = match cmd {
            Command::Wait | Command::Count => true,
            command => {
                self.input = match command {
                    Command::Key(code) => windows::Pending::key(game, code),
                    Command::Drag(a, b) => windows::Pending::drag(game, a, b),
                    Command::Eat | Command::CountAndEat => {
                        windows::MealCursor::click(game, &mut self.meal_cursor)
                    }
                    _ => unreachable!(),
                };
                self.input.is_some()
            }
        };
        if count {
            stats.session.food += 1;
            stats.total.food += 1;
            stats.save();
        }
        if !ok {
            self.meal_cursor = None;
            self.cycle.stop("Input blocked. Restart training");
        }
        self.status = format!("{}%   {}", v.percent, self.cycle.status);
        self.schedule();
    }
}

#[cfg(test)]
mod tests {
    use super::vision::Slot;
    use super::*;
    fn scene(hunger: u8) -> View {
        View {
            percent: hunger,
            slots: vec![Slot {
                center: (400, 525),
                empty: false,
                selected: false,
                stack: false,
            }],
            ..Default::default()
        }
    }
    #[test]
    fn solo_inventory_reserves_slot_one_even_after_the_last_tool_vanishes() {
        let mut cycle = Cycle::default();
        let cfg = Config::default();
        let mut v = View {
            percent: 22,
            ..Default::default()
        };
        let mode = crate::solo::MODE;
        assert_eq!(cycle.decide(&v, cfg, mode), Command::Wait);
        assert_eq!(cycle.decide(&v, cfg, mode), Command::Key(cfg.key));
        v.inventory = true;
        v.slots = (0..10)
            .map(|i| Slot {
                center: (89 + 69 * i, 525),
                empty: true,
                stack: false,
                selected: false,
            })
            .collect();
        v.stacks = vec![(122, 186)];
        assert_eq!(cycle.decide(&v, cfg, mode), Command::Wait);
        assert_eq!(cycle.decide(&v, cfg, mode), Command::Wait);
        assert_eq!(
            cycle.decide(&v, cfg, mode),
            Command::Drag((122, 186), v.slots[1].center)
        );
        assert_eq!(v.destination(mode), Some(1));
    }
    #[test]
    fn protected_drag_rescans_once_but_stops_on_input_failure() {
        let mut v = scene(20);
        v.inventory = true;
        v.slots.push(Slot {
            center: (157, 525),
            empty: true,
            selected: false,
            stack: false,
        });
        v.stacks.push((109, 190));
        let cfg = Config::default();
        for stale in [false, true] {
            let mut c = Cycle {
                protected: true,
                stage: Stage::Refill,
                ..Default::default()
            };
            for attempt in 0..=usize::from(stale) {
                assert_eq!(c.decide(&v, cfg, 2), Command::Wait);
                assert_eq!(
                    c.decide(&v, cfg, 2),
                    Command::Drag(v.stacks[0], v.slots[1].center)
                );
                assert_eq!(c.stage, Stage::VerifyDrag(1));
                c.reject_drag(stale);
                if stale && attempt == 0 {
                    assert_eq!(c.stage, Stage::Refill);
                    assert!(c.last_grid.is_none());
                }
            }
            assert_eq!(c.stage, Stage::Stopped);
            assert_eq!(c.decide(&v, cfg, 2), Command::Wait);
        }
    }

    #[test]
    fn protected_meal_restores_unreserved_lift_tool_or_sp_style() {
        let cfg = Config::default();
        for (mode, original) in [(2, 3), (3, 3), (0, 0)] {
            let mut c = Cycle {
                protected: true,
                ..Default::default()
            };
            let mut v = scene(20);
            v.slots.resize(4, v.slots[0]);
            v.slots[original].selected = true;
            v.slots[2].stack = true;
            assert_eq!(c.decide(&v, cfg, mode), Command::Wait);
            assert_eq!(c.decide(&v, cfg, mode), Command::Key(digit(original)));
            v.slots[original].selected = false;
            assert_eq!(c.decide(&v, cfg, mode), Command::Key(digit(2)));
            v.slots[2].selected = true;
            assert_eq!(c.decide(&v, cfg, mode), Command::Eat);
            v.percent = cfg.high;
            assert_eq!(c.decide(&v, cfg, mode), Command::Count);
            assert_eq!(c.decide(&v, cfg, mode), Command::Key(digit(2)));
            v.slots[2].selected = false;
            assert_eq!(c.decide(&v, cfg, mode), Command::Key(digit(original)));
            v.slots[original].selected = true;
            assert_eq!(c.decide(&v, cfg, mode), Command::Wait);
            assert_eq!(c.stage, Stage::Idle);
        }
    }

    #[test]
    fn unstacked_supplement_is_never_saved_for_restoration() {
        for (mode, key) in [(2, 0), (3, 0), (0, 1)] {
            let mut v = scene(20);
            v.slots.resize(3, v.slots[0]);
            v.slots[key].selected = true;
            v.slots[2].stack = true;
            let cfg = Config::default();
            let mut c = Cycle {
                protected: true,
                ..Default::default()
            };
            assert_eq!(c.decide(&v, cfg, mode), Command::Wait);
            assert_eq!(c.decide(&v, cfg, mode), Command::Key(digit(2)));
            assert_eq!(c.original, None);
            v.slots[key].selected = false;
            v.percent = cfg.high;
            assert_eq!(c.decide(&v, cfg, mode), Command::Wait);
            assert_eq!(c.stage, Stage::Idle);
        }
    }

    #[test]
    fn protected_food_never_clicks_or_refills_a_reserved_key() {
        for (mode, reserved) in [(0, 2), (2, 1), (3, 1)] {
            let mut v = scene(20);
            v.slots.resize(4, v.slots[0]);
            for tile in &mut v.slots {
                tile.stack = true;
            }
            v.slots[reserved - 1].selected = true;
            let mut c = Cycle {
                protected: true,
                ..Default::default()
            };
            let cfg = Config::default();
            assert_eq!(c.decide(&v, cfg, mode), Command::Wait);
            assert_eq!(c.decide(&v, cfg, mode), Command::Key(digit(reserved)));
            c.stage = Stage::Equip(reserved - 1);
            assert_eq!(c.decide(&v, cfg, mode), Command::Wait);
            c.stage = Stage::WaitMeal {
                slot: reserved - 1,
                before: 20,
            };
            assert_eq!(c.decide(&v, cfg, mode), Command::Wait);
            c.stage = Stage::Open;
            v.inventory = true;
            v.stacks = vec![(109, 190)];
            for (i, tile) in v.slots.iter_mut().enumerate() {
                tile.empty = true;
                tile.selected = false;
                tile.stack = false;
                tile.center = (88 + 69 * i as i32, 525);
            }
            for _ in 0..2 {
                assert_eq!(c.decide(&v, cfg, mode), Command::Wait);
            }
            assert_eq!(
                c.decide(&v, cfg, mode),
                Command::Drag((109, 190), v.slots[reserved].center)
            );
        }
    }

    #[test]
    fn full_cycle() {
        let mut s = Cycle::default();
        let cfg = Config::default();
        let mut v = scene(31);
        v.slots[0].selected = true;
        assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        v.percent = 30;
        assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        assert_eq!(s.decide(&v, cfg, 0), Command::Key(49));
        assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        v.slots[0].selected = false;
        assert_eq!(s.decide(&v, cfg, 0), Command::Key(0xc0));
        v.inventory = true;
        v.slots.push(Slot {
            center: (157, 525),
            empty: true,
            selected: false,
            stack: false,
        });
        v.stacks.push((371, 190));
        assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        assert_eq!(s.decide(&v, cfg, 0), Command::Drag((371, 190), (157, 525)));
        v.slots[1].empty = false;
        v.slots[1].stack = true;
        assert_eq!(s.decide(&v, cfg, 0), Command::Key(0xc0));
        v.inventory = false;
        assert_eq!(s.decide(&v, cfg, 0), Command::Key(50));
        assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        v.slots[1].selected = true;
        assert_eq!(s.decide(&v, cfg, 0), Command::Eat);
        assert_eq!(s.decide(&v, cfg, 0), Command::Eat);
        v.percent = 59;
        assert_eq!(s.decide(&v, cfg, 0), Command::CountAndEat);
        assert_eq!(s.decide(&v, cfg, 0), Command::Eat);
        v.percent = 80;
        assert_eq!(s.decide(&v, cfg, 0), Command::Count);
        assert_eq!(s.decide(&v, cfg, 0), Command::Key(50));
        v.slots[1].selected = false;
        assert_eq!(s.decide(&v, cfg, 0), Command::Key(49));
        assert_eq!(s.stage, Stage::Restore(0));
        assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        assert_eq!(s.stage, Stage::Restore(0));
        v.slots[0].selected = true;
        assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        assert_eq!(s.stage, Stage::Idle);
    }
    #[test]
    fn reserved_slots_and_failed_meal() {
        let mut v = scene(29);
        v.slots = vec![
            Slot {
                center: (0, 0),
                empty: false,
                selected: false,
                stack: true
            };
            10
        ];
        for (i, start) in [1, 2, 0, 0, 1, 0, 0].into_iter().enumerate() {
            assert_eq!(v.food(i), Some(start));
            assert_eq!(v.destination(i), None);
        }
        v.slots[2].selected = true;
        let mut s = Cycle {
            stage: Stage::Equip(2),
            ..Default::default()
        };
        let c = Config::default();
        assert_eq!(s.decide(&v, c, 1), Command::Eat);
        let mut retries = 0;
        for _ in 0..100 {
            if s.decide(&v, c, 1) == Command::Eat {
                retries += 1;
            }
        }
        assert!(retries > 1 && retries < 100);
        assert_eq!(s.stage, Stage::Stopped);
        assert_eq!(digit(9), b'0' as u16);
    }
    #[test]
    fn rapid_clicks_need_the_same_visible_stack_and_stop_on_timeout() {
        let cfg = Config::default();
        let mut v = scene(28);
        v.slots.resize(3, v.slots[0]);
        v.slots[1].stack = true;
        v.slots[1].selected = true;
        v.slots[2].stack = true;
        let mut s = Cycle {
            stage: Stage::Equip(1),
            ..Default::default()
        };
        assert_eq!(s.decide(&v, cfg, 0), Command::Eat);
        assert!(s.stage.after_input_ms() <= 100);
        for _ in 0..6 {
            assert_eq!(s.decide(&v, cfg, 0), Command::Eat);
        }
        v.slots[1].selected = false;
        assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        v.slots[2].selected = true;
        assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        v.slots[2].selected = false;
        v.slots[1].selected = true;
        v.slots[1].stack = false;
        assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        v.slots[1].stack = true;
        s.meal_started = Some(Instant::now() - MEAL_TIMEOUT);
        assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        assert_eq!(s.stage, Stage::Stopped);
        assert_eq!(s.meals, 0);
    }

    #[test]
    fn rapid_clicks_replay_six_meals_with_ignored_clicks_and_stop_at_target() {
        for mode in 0..7 {
            let slot = first_slot(mode);
            let cfg = Config::default();
            let mut v = scene(28);
            v.slots.resize(slot + 1, v.slots[0]);
            v.slots[slot].stack = true;
            v.slots[slot].selected = true;
            let mut s = Cycle {
                stage: Stage::Equip(slot),
                ..Default::default()
            };
            let mut report = FoodTest::default();
            let mut step = |s: &mut Cycle, v: &View| {
                let before = s.stage;
                let cmd = s.decide(v, cfg, mode);
                report.record(v.percent, before, s.stage, &cmd);
                cmd
            };
            for (meal, p) in [38, 47, 58, 67, 77, 86].into_iter().enumerate() {
                for _ in 0..12 {
                    assert_eq!(step(&mut s, &v), Command::Eat);
                }
                assert_eq!(s.meals, meal);
                v.percent = p;
                let expected = if p < cfg.high {
                    Command::CountAndEat
                } else {
                    Command::Count
                };
                assert_eq!(step(&mut s, &v), expected);
                assert_eq!(s.meals, meal + 1);
            }
            assert_eq!(step(&mut s, &v), Command::Key(digit(slot)));
            v.slots[slot].selected = false;
            assert_eq!(step(&mut s, &v), Command::Wait);
            assert_eq!(s.stage, Stage::Idle);
            assert_eq!(report.eaten, 6);
        }
    }

    #[test]
    fn no_follow_up_at_limit_or_if_the_last_serving_disappears() {
        for last in [true, false] {
            let mut v = scene(20);
            v.slots[0].stack = true;
            v.slots[0].selected = true;
            let mut s = Cycle {
                stage: Stage::Equip(0),
                meals: if last { 0 } else { MEAL_LIMIT - 1 },
                ..Default::default()
            };
            assert_eq!(s.decide(&v, Config::default(), 2), Command::Eat);
            v.percent = 30;
            if last {
                v.slots.clear();
            }
            assert_eq!(s.decide(&v, Config::default(), 2), Command::Count);
            let cmd = s.decide(&v, Config::default(), 2);
            if last {
                assert_eq!(cmd, Command::Key(Config::default().key));
            } else {
                assert_eq!(cmd, Command::Wait);
                assert_eq!(s.stage, Stage::Stopped);
            }
        }
    }

    #[test]
    fn first_drag_waits_for_inventory_and_stable_source_and_destination() {
        let cfg = Config::default();
        let mut s = Cycle {
            stage: Stage::Open,
            ..Default::default()
        };
        let mut v = scene(28);
        v.slots.push(Slot {
            center: (157, 525),
            empty: true,
            selected: false,
            stack: false,
        });
        v.slots.push(Slot {
            center: (227, 525),
            empty: true,
            selected: false,
            stack: false,
        });
        v.stacks.push((110, 190));
        assert!(s.stage.after_input_ms() >= 500);
        for _ in 0..2 {
            assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        }
        v.inventory = true;
        for _ in 0..2 {
            assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        }
        v.inventory = false;
        assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        v.inventory = true;
        for _ in 0..2 {
            assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        }
        v.stacks[0] = (372, 314);
        for _ in 0..2 {
            assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        }
        v.slots[1].empty = false;
        for _ in 0..2 {
            assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        }
        assert_eq!(s.decide(&v, cfg, 0), Command::Drag((372, 314), (227, 525)));
    }

    #[test]
    fn a_missed_drag_can_retry_once_only_when_the_grid_was_unchanged() {
        let cfg = Config::default();
        for changed in [false, true] {
            let mut s = Cycle {
                stage: Stage::Open,
                ..Default::default()
            };
            let mut v = scene(28);
            v.inventory = true;
            v.slots.push(Slot {
                center: (157, 525),
                empty: true,
                selected: false,
                stack: false,
            });
            v.stacks.push((110, 190));
            let mut moves = 0;
            for tick in 0..90 {
                if tick == 7 && changed {
                    v.stacks[0] = (173, 190);
                }
                match s.decide(&v, cfg, 0) {
                    Command::Drag((110, 190), (157, 525)) => moves += 1,
                    Command::Wait => {}
                    other => panic!("Unexpected input {other:?}"),
                }
            }
            assert_eq!(moves, if changed { 1 } else { 2 });
            assert_eq!(s.stage, Stage::Stopped);
        }
    }

    #[test]
    fn refill_rescans_after_each_drag_until_full_or_out_of_stacks() {
        let cfg = Config::default();
        for mode in 0..7 {
            for available in [2, 12] {
                let mut v = scene(22);
                v.inventory = true;
                v.slots = (0..10)
                    .map(|i| Slot {
                        center: (88 + i * 69, 525),
                        empty: i != 4,
                        selected: false,
                        stack: false,
                    })
                    .collect();
                let mut s = Cycle {
                    stage: Stage::Open,
                    ..Default::default()
                };
                let mut moved = 0;
                v.stacks = (0..available)
                    .map(|i| (110 + 65 * (i % 8), 190 + 62 * (i / 8)))
                    .collect();
                for _ in 0..50 {
                    match s.decide(&v, cfg, mode) {
                        Command::Wait => assert_ne!(s.stage, Stage::Stopped),
                        Command::Drag(from, to) => {
                            assert_eq!(from, v.stacks.remove(0));
                            let i = v.destination(mode).unwrap();
                            assert_eq!(to, v.slots[i].center);
                            assert!(i >= first_slot(mode) && i != 4);
                            assert_eq!(s.decide(&v, cfg, mode), Command::Wait);
                            v.slots[i].empty = false;
                            v.slots[i].stack = true;
                            moved += 1;
                        }
                        Command::Key(k) => {
                            assert_eq!(k, cfg.key);
                            break;
                        }
                        other => panic!("Unexpected action {other:?}"),
                    }
                }
                assert!(matches!(s.stage, Stage::Close(_)));
                assert_eq!(moved, (available as usize).min(9 - first_slot(mode)));
                v.inventory = false;
                assert_eq!(
                    s.decide(&v, cfg, mode),
                    Command::Key(digit(first_slot(mode)))
                );
            }
        }
    }
    #[test]
    fn food_animation_counts_once_and_skips_missing_stacks() {
        let cfg = Config::default();
        let mut v = scene(22);
        v.slots.resize(10, v.slots[0]);
        v.slots[9].stack = true;
        let mut s = Cycle {
            stage: Stage::Clear,
            ..Default::default()
        };
        assert_eq!(s.decide(&v, cfg, 0), Command::Key(48));
        v.slots[9].selected = true;
        assert_eq!(s.decide(&v, cfg, 0), Command::Eat);
        v.percent = 23;
        assert_eq!(s.decide(&v, cfg, 0), Command::CountAndEat);
        v.percent = 34;
        assert_eq!(s.decide(&v, cfg, 0), Command::Wait);
        v.slots[9].selected = false;
        v.slots[9].stack = false;
        assert_eq!(s.decide(&v, cfg, 0), Command::Key(cfg.key));
        assert_eq!(s.meals, 1);
    }
    #[test]
    fn empty_inventory_stays_stopped_even_if_hunger_changes() {
        let cfg = Config::default();
        let mut v = scene(cfg.low);
        let mut cycle = Cycle::default();
        assert_eq!(cycle.decide(&v, cfg, 0), Command::Wait);
        assert_eq!(cycle.decide(&v, cfg, 0), Command::Key(cfg.key));
        v.inventory = true;
        v.slots.push(Slot {
            center: (157, 525),
            selected: false,
            empty: true,
            stack: false,
        });
        for _ in 0..25 {
            assert_eq!(cycle.decide(&v, cfg, 0), Command::Wait);
            assert_ne!(cycle.stage, Stage::Idle);
        }
        assert_eq!(cycle.stage, Stage::Stopped);
        assert!(cycle.status.contains("No food"));
        v.inventory = false;
        v.percent = cfg.high;
        assert_eq!(cycle.decide(&v, cfg, 0), Command::Wait);
        assert_eq!(cycle.stage, Stage::Stopped);
    }
    #[test]
    fn low_food_with_inventory_already_open_stops() {
        let mut v = scene(10);
        v.inventory = true;
        let mut cycle = Cycle::default();
        for _ in 0..2 {
            assert_eq!(cycle.decide(&v, Config::default(), 0), Command::Wait);
        }
        assert_eq!(cycle.stage, Stage::Stopped);
    }
    #[test]
    fn saved_preferences() {
        let mut cfg = Config {
            key: 0xde,
            ..Default::default()
        };
        cfg.enabled[1] = true;
        assert_eq!(cfg.stop_name(), "Space");
        for raw in ["30 80 192 127", "30 80 192 127 0"] {
            assert_eq!(Config::parse(raw).unwrap().stop_name(), "Space");
        }
        cfg.stop_key = None;
        assert_eq!(Config::parse(&cfg.encode()).unwrap().stop_name(), "Any key");
        cfg.stop_key = Some(0x77);
        assert_eq!(Config::parse(&cfg.encode()).unwrap().stop_name(), "F8");
        let copy = Config::parse(&cfg.encode()).unwrap();
        assert_eq!(copy.key_name(), "'");
        assert_eq!(copy.enabled, cfg.enabled);
        assert!(Config::parse("90 80 192 0").is_none());
    }
    #[test]
    #[ignore = "read-only diagnostic for a running Roblox client"]
    fn live_detection() {
        unsafe {
            crate::SetThreadDpiAwarenessContext(crate::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let game = crate::find_player();
        assert!(!game.is_null());
        let mut cycle = Cycle::default();
        for _ in 0..3 {
            let view = windows::capture(game)
                .expect("capture")
                .read()
                .expect("HUD");
            let cmd = cycle.decide(&view, Config::default(), 0);
            println!("SP {view:?} => {cmd:?} (no input)");
            std::thread::sleep(Duration::from_millis(480));
        }
    }
}

#[test]
fn reset_only_changed_setting() {
    let mut c = Config {
        low: 40,
        high: 90,
        key: 0xde,
        ..Config::default()
    };
    c.reset(false);
    assert_eq!((c.low, c.high, c.key), (30, 90, 0xde));
    c.low = 85;
    assert!(c.resets_both(true));
    c.reset(true);
    assert_eq!((c.low, c.high), (30, 80));
}

#[test]
fn auto_eat_defaults_on_and_respects_saved_opt_out() {
    let mut cfg = Config::default();
    assert_eq!(cfg.enabled, [true; 7]);
    cfg.enabled[1] = false;
    assert_eq!(Config::parse(&cfg.encode()).unwrap().enabled, cfg.enabled);
}

#[test]
#[ignore = "Selected hamburger on the 2–0 hotbar after closing inventory"]
fn replay_solo_selected_hamburger() {
    let crop = image::open(std::env::var_os("SOLO_FOOD").unwrap())
        .unwrap()
        .into_rgb8();
    let mut frame = vision::Frame(vec![0; vision::WIDTH * vision::HEIGHT]);
    for (x, y, pixel) in crop.enumerate_pixels() {
        frame.0[(y as usize + 398) * vision::WIDTH + x as usize + 71] =
            u32::from_be_bytes([0, pixel[0], pixel[1], pixel[2]]);
    }
    let mut view = frame.hotbar_view();
    view.percent = 28;
    let mode = crate::solo::MODE;
    let mut cycle = Cycle {
        stage: Stage::Equip(1),
        ..Default::default()
    };
    let mut cmd = Command::Wait;
    for _ in 0..55 {
        cmd = cycle.decide(&view, Config::default(), mode);
        if cmd != Command::Wait || cycle.stage == Stage::Stopped {
            break;
        }
    }
    assert_eq!(
        cmd,
        Command::Eat,
        "{} · selected {:?} · {:?}",
        cycle.status,
        view.equipped(),
        view.slots
    );
    assert_eq!(view.equipped(), Some(1));
    assert_eq!(view.food(mode), Some(1));
    assert!(!view.inventory);
    assert_eq!(view.slots.len(), 10);
    assert!(view.slots[0].empty);
    assert!(view.slots[1..].iter().all(|tile| tile.stack && !tile.empty));
    assert_eq!(cycle.decide(&view, Config::default(), mode), Command::Eat);
    view.percent = 42;
    assert_eq!(
        cycle.decide(&view, Config::default(), mode),
        Command::CountAndEat
    );
    assert_eq!(cycle.meals, 1);
}
