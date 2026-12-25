use super::{
    health::Meter,
    vision::{Slot, View},
};
use crate::combat::{HEALTH_AREA, health_percent};
use std::collections::VecDeque;

// Work in real HUD pixels to avoid compounding rounding on every damage tick.
const RESERVE: u8 = 5; // just over two percent at 800 × 599
const RESPONSE_MS: u64 = 200;
const FULL_CONFIRM_MS: u64 = 240;
pub(super) const DEAD: &str = "0% HP. Solo Durability stopped.";
pub(super) const RED: &str = "Red HP bar. Solo Durability stopped.";
const ACTIVE_MISSING_MS: u64 = 240;
const IDLE_MISSING_MS: u64 = 2200;

#[derive(Default, Debug)]
pub(super) struct Drain {
    pub peak: u8,
    low: u8,
    last_drop: u64,
    // A hit may animate over several frames. Also cover multiple quick hits
    // that could land before the game handles the stop click.
    recent: VecDeque<(u64, u8)>,
}
impl Drain {
    fn start(&mut self, now: u64, hp: u8) {
        *self = Self {
            low: hp,
            last_drop: now,
            ..Self::default()
        };
    }
    pub fn observe(&mut self, now: u64, hp: u8) {
        if hp >= self.low {
            return;
        }
        while self
            .recent
            .front()
            .is_some_and(|(t, _)| now - *t >= RESPONSE_MS)
        {
            self.recent.pop_front();
        }
        self.recent.push_back((now, self.low));
        self.low = hp;
        self.last_drop = now;
        self.peak = self.peak.max(self.recent[0].1 - hp);
    }
    fn cutoff(&self, hp: u8) -> bool {
        hp <= self.peak.saturating_add(RESERVE)
    }
    pub fn forecast(&self, hp: u8) -> Option<u8> {
        if self.peak == 0 {
            return None;
        }
        let hits = hp.saturating_sub(RESERVE + 1) / self.peak;
        Some(hp - hits * self.peak)
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    #[default]
    Inspect,
    Clearing,
    Bought,
    Equipping,
    Active,
    Stopping,
    Healing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Command {
    Buy,
    Key(usize),
    Start,
    Stop,
    StopHidden,
    Eat,
}
type Decision = Result<Option<Command>, &'static str>;

#[derive(Default)]
pub(super) struct Session {
    pub phase: Phase,
    since: u64,
    full_since: Option<u64>,
    missing_since: Option<u64>,
    unreadable_since: Option<u64>,
    stable: Option<(Slot, Option<usize>, u64)>,
    pub drain: Drain,
    pub hp: Option<u8>,
    pub target: Option<u8>,
    pub rounds: u32,
    after_stop_low: u8,
    last_change: u64,
}
impl Session {
    pub fn rechecking(&self) -> bool {
        self.missing_since.is_some()
    }
    pub fn watching(&self) -> bool {
        matches!(self.phase, Phase::Active | Phase::Stopping)
    }
    pub fn draining(&self) -> bool {
        self.phase == Phase::Active && self.drain.peak > 1
    }
    fn enter(&mut self, phase: Phase, now: u64) {
        self.phase = phase;
        self.since = now;
        self.stable = None;
        self.missing_since = None;
        self.unreadable_since = None;
    }
    fn settled(&mut self, v: View, now: u64) -> bool {
        if let Some((slot, equipped, since)) = self.stable
            && slot == v.slot
            && equipped == v.equipped
        {
            return now - since >= 80;
        }
        self.stable = Some((v.slot, v.equipped, now));
        false
    }
    pub fn safe_to_buy(view: View, hungry: bool) -> bool {
        view.hp.pixels().is_some_and(|n| health_percent(n) == 100)
            && view.hunger.is_some()
            && view.slot == Slot::Empty
            && view.equipped.is_none()
            && !hungry
    }
    pub fn sample_hp(&mut self, meter: Meter, now: u64) -> Result<Option<u8>, &'static str> {
        match meter {
            Meter::Red => {
                self.hp = None;
                Err(RED)
            }
            Meter::Pixels(n) if health_percent(n) == 0 => {
                self.hp = Some(0);
                Err(DEAD)
            }
            Meter::Pixels(n) if i32::from(n) <= HEALTH_AREA.w => {
                self.hp = Some(n);
                self.missing_since = None;
                Ok(Some(n))
            }
            _ => {
                self.hp = None;
                self.full_since = None;
                self.stable = None;
                let since = *self.missing_since.get_or_insert(now);
                // Only a running tool requires an emergency response. A second
                // click during recovery could switch it right back on.
                let (timeout, reason) = match self.phase {
                    Phase::Active => (
                        ACTIVE_MISSING_MS,
                        "HP hidden during training. Check the tool.",
                    ),
                    Phase::Stopping | Phase::Healing => {
                        (IDLE_MISSING_MS, "HP hidden during recovery. Check the HUD.")
                    }
                    _ => (IDLE_MISSING_MS, "HP hidden. Check the HUD."),
                };
                if now - since >= timeout {
                    return Err(reason);
                }
                Ok(None)
            }
        }
    }
    // During a drain, inspect the whole HUD before sending an emergency
    // stop. If HP has returned, use it for the normal cutoff instead.
    pub fn step_checked(
        &mut self,
        v: View,
        hungry: bool,
        now: u64,
        recheck: impl FnOnce() -> Option<(View, bool)>,
    ) -> Decision {
        let action = self.step(v, hungry, now);
        if v.hp == Meter::Hidden
            && action.is_err()
            && self.draining()
            && let Some((fresh, stamina_visible)) = recheck()
        {
            if fresh.hp != Meter::Hidden {
                return self.step(fresh, false, now);
            }
            if stamina_visible && fresh.selected_for_stop() {
                return Ok(Some(Command::StopHidden));
            }
        }
        action
    }
    pub fn step(&mut self, v: View, hungry: bool, now: u64) -> Decision {
        let Some(hp) = self.sample_hp(v.hp, now)? else {
            return Ok(None);
        };
        let elapsed = now - self.since;
        match self.phase {
            Phase::Active => {
                self.drain.observe(now, hp);
                self.target = self.drain.forecast(hp);
                if self.drain.cutoff(hp) {
                    self.target = Some(hp);
                    self.enter(Phase::Stopping, now);
                    self.after_stop_low = hp;
                    self.last_change = now;
                    return Ok(Some(Command::Stop));
                }
                // If the game ended the effect itself, never toggle it back on.
                if self.draining()
                    && hp >= self.drain.low.saturating_add(3)
                    && now - self.drain.last_drop >= 2000
                {
                    self.target = Some(self.drain.low);
                    self.after_stop_low = self.drain.low;
                    self.enter(Phase::Healing, now);
                } else if now - self.drain.last_drop >= 8000 {
                    return Err("No HP drain. Check the durability tool.");
                }
                return Ok(None);
            }
            Phase::Stopping => {
                if hp < self.after_stop_low {
                    self.after_stop_low = hp;
                    self.last_change = now;
                    self.target = Some(hp);
                    if elapsed > 600 {
                        return Err("HP still falling. Check the tool now.");
                    }
                }
                if hp >= self.after_stop_low.saturating_add(2) && now - self.last_change >= 350 {
                    self.enter(Phase::Healing, now);
                } else if elapsed > 25_000 {
                    return Err("Healing not detected. Check the tool.");
                }
                return Ok(None);
            }
            Phase::Healing if hp.saturating_add(2) < self.after_stop_low => {
                return Err("HP still falling. Check the tool now.");
            }
            Phase::Healing | Phase::Inspect if elapsed > 300_000 => {
                return Err("Healing timed out. Check HP.");
            }
            Phase::Bought if elapsed > 5500 => {
                return Err("Purchase unconfirmed. Check slot 1 and cash.");
            }
            Phase::Equipping if elapsed > 3000 => return Err("Slot 1 equip not confirmed."),
            Phase::Clearing if elapsed > 3000 => {
                return Err("Could not unequip the previous item.");
            }
            _ => {}
        }
        if v.slot == Slot::Inventory {
            return Err("Close inventory first.");
        }
        if v.hunger.is_none() || v.slot == Slot::Unreadable {
            self.full_since = None;
            self.stable = None;
            if now - *self.unreadable_since.get_or_insert(now) > 4000 {
                return Err("Hotbar or hunger unreadable. Check the HUD.");
            }
            return Ok(None);
        }
        self.unreadable_since = None;
        let settled = self.settled(v, now);
        match v.slot {
            Slot::Other | Slot::Misplaced if !settled => return Ok(None),
            Slot::Other => return Err("Clear slot 1 or put Solo Durability there."),
            Slot::Misplaced => return Err("Move Solo Durability to slot 1."),
            _ => {}
        }
        if self.phase == Phase::Bought {
            if v.slot != Slot::Tool || !settled {
                return Ok(None);
            }
            self.enter(Phase::Inspect, now);
        }
        if self.phase == Phase::Clearing {
            if v.equipped.is_some() || !settled {
                return Ok(None);
            }
            self.enter(Phase::Inspect, now);
        }
        if self.phase == Phase::Equipping {
            if v.slot != Slot::Tool || v.equipped != Some(0) || !settled {
                return Ok(None);
            }
            self.enter(Phase::Inspect, now);
        }
        if hungry {
            self.full_since = None;
            self.stable = None;
            return Ok(Some(Command::Eat));
        }
        if health_percent(hp) != 100 {
            self.full_since = None;
            return Ok(None);
        }
        if now - *self.full_since.get_or_insert(now) < FULL_CONFIRM_MS || !settled {
            return Ok(None);
        }
        if self.phase == Phase::Healing {
            self.rounds = self.rounds.saturating_add(1);
            self.enter(Phase::Inspect, now);
        }
        if v.slot == Slot::Tool {
            if v.equipped != Some(0) {
                self.enter(Phase::Equipping, now);
                return Ok(Some(Command::Key(0)));
            }
            self.drain.start(now, hp);
            self.full_since = None;
            self.target = None;
            self.enter(Phase::Active, now);
            return Ok(Some(Command::Start));
        }
        if let Some(index) = v.equipped {
            self.enter(Phase::Clearing, now);
            return Ok(Some(Command::Key(index)));
        }
        if Self::safe_to_buy(v, hungry) {
            self.enter(Phase::Bought, now);
            return Ok(Some(Command::Buy));
        }
        Ok(None)
    }
}
