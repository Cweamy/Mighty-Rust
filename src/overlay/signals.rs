//! Only real farming transitions can request a replay or event notification.
use super::*;
use crate::combat::LogMode;
use replay::Trigger;

const START: u8 = 1;
const FOOD: u8 = 2;
const EMPTY: u8 = 4;
const INTERRUPTED: u8 = 8;
const STOP: u8 = 16;
const ATTACK: u8 = 32;
const LOG: u8 = 64;
const EXIT: u8 = 128;

#[derive(Default)]
pub(super) struct Signals {
    mode: Option<usize>,
    food: u64,
    attacked: bool,
    closing: bool,
}

impl Signals {
    fn observe(
        &mut self,
        active: Option<usize>,
        evading: bool,
        red: bool,
        food: u64,
        reason: Option<&str>,
        log: Option<LogMode>,
    ) -> (u8, Option<usize>) {
        let before = self.mode;
        // Evasion releases training input but still belongs to the same run.
        let after = if log.is_some() {
            None
        } else if evading {
            before
        } else {
            active
        };
        let mut mask = 0;
        if before.is_none() && after.is_some() {
            mask |= START;
        }
        if before.is_some() {
            if food > self.food {
                mask |= FOOD;
            }
            if after.is_none() {
                mask |= STOP;
                if let Some(s) = reason {
                    mask |= if s.starts_with("No food detected") {
                        EMPTY
                    } else {
                        INTERRUPTED
                    };
                }
            }
            if log == Some(LogMode::Close) {
                mask |= LOG;
            }
        }
        let attacked =
            red && before.or(after).is_some() && before.or(after) != Some(crate::solo::MODE);
        if attacked && !self.attacked {
            mask |= ATTACK;
        }
        self.attacked = attacked && after.is_some();
        self.food = food;
        self.mode = after;
        (mask, before.or(after))
    }
    fn finish(&mut self, game_closed: bool) -> (u8, Option<usize>) {
        let mode = self.mode.take();
        let mut mask = if mode.is_some() { STOP } else { 0 };
        if game_closed && !self.closing {
            mask |= EXIT;
        }
        (mask, mode)
    }
}

fn replay_for(trigger: Trigger, mask: u8) -> bool {
    match trigger {
        Trigger::Attack => mask & ATTACK != 0,
        Trigger::CombatLog => mask & LOG != 0,
        Trigger::Stop => mask & STOP != 0,
        Trigger::Off => false,
    }
}
impl Overlay {
    pub(super) unsafe fn process_signals(&mut self, hwnd: HWND) {
        let log = self.combat.take_log();
        let (mask, mode) = self.signals.observe(
            self.stats.active,
            self.combat.evading(),
            self.combat.attacked(),
            self.stats.session.food,
            self.eat.stop_reason(),
            log,
        );
        if replay_for(self.replay.trigger, mask) {
            self.replay.fire(self.game, self.replay.trigger);
        }
        if let Some(action) = log {
            // The recorder shortcut must be dispatched before requesting close.
            if action == LogMode::Close
                && GetForegroundWindow() == self.game
                && is_player(self.game)
            {
                self.signals.closing = PostMessageW(self.game, WM_CLOSE, 0, 0) != 0;
            }
            self.combat.suspend();
            self.combat.result = if action == LogMode::Stop {
                "Stopped at critical HP"
            } else if self.signals.closing {
                "Combat log requested"
            } else {
                "Roblox stayed open. Check focus."
            }
            .into();
            self.open = true;
            InvalidateRect(hwnd, null_mut(), 0);
        }
        if mask != 0 {
            self.prefs.notify(mask, mode);
        }
    }
    pub(super) unsafe fn finish_signals(&mut self) {
        let (mask, mode) = self.signals.finish(IsWindow(self.game) == 0);
        self.prefs.notify(mask, mode);
        self.prefs.finish_delivery();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn events_are_edges_not_frame_counts() {
        let mut state = Signals::default();
        assert_eq!(state.observe(None, false, false, 0, None, None).0, 0);
        assert_eq!(state.observe(Some(0), false, false, 0, None, None).0, START);
        assert_eq!(state.observe(Some(0), false, false, 1, None, None).0, FOOD);
        assert_eq!(state.observe(Some(0), false, true, 1, None, None).0, ATTACK);
        assert_eq!(state.observe(None, true, true, 1, None, None), (0, Some(0)));
        assert_eq!(
            state.observe(None, false, true, 1, None, Some(LogMode::Close)),
            (LOG | STOP, Some(0))
        );
        assert!(replay_for(Trigger::CombatLog, LOG | STOP));
        assert!(!replay_for(Trigger::Attack, LOG | STOP));
        assert!(!replay_for(Trigger::Off, u8::MAX));
        state.closing = true;
        assert_eq!(state.finish(true).0, 0);
    }
    #[test]
    fn stop_only_and_food_do_not_log_out() {
        let mut state = Signals::default();
        state.observe(Some(2), false, false, 0, None, None);
        let mask = state
            .observe(None, false, false, 0, None, Some(LogMode::Stop))
            .0;
        assert_eq!(mask, STOP);
        assert!(replay_for(Trigger::Stop, mask));
        assert!(!replay_for(Trigger::CombatLog, mask));
        state.observe(Some(3), false, false, 0, None, None);
        assert_eq!(
            state
                .observe(
                    None,
                    false,
                    false,
                    0,
                    Some("No food detected. Restock first"),
                    None
                )
                .0,
            STOP | EMPTY
        );
        assert_eq!(
            state
                .observe(None, false, false, 0, Some("No food detected"), None)
                .0,
            0
        );
        assert_eq!(
            state
                .observe(Some(crate::solo::MODE), false, true, 0, None, None)
                .0,
            START
        );
        assert_eq!(state.finish(true).0, EXIT | STOP);
    }
}
