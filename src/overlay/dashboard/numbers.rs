//! Number inputs shared between training profiles and Macro settings.
use super::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::overlay) enum Number {
    Hunger(bool),
    Health(bool),
    Turn,
}
impl Number {
    fn next(self) -> Option<Self> {
        match self {
            Self::Hunger(false) => Some(Self::Hunger(true)),
            Self::Health(false) => Some(Self::Turn),
            Self::Turn => Some(Self::Health(true)),
            _ => None,
        }
    }
    fn bounds(self, ui: &Overlay) -> (i32, i32) {
        let c = ui.combat.cfg;
        let f = ui.eat.config;
        match self {
            Self::Hunger(false) => (0, i32::from(f.high) - 1),
            Self::Hunger(true) => (i32::from(f.low) + 1, 100),
            Self::Health(false) => (i32::from(c.log_hp) + 1, 100),
            Self::Health(true) => (1, i32::from(c.run_hp) - 1),
            Self::Turn => (100, 4000),
        }
    }
    fn value(self, ui: &Overlay) -> i32 {
        match self {
            Self::Hunger(false) => i32::from(ui.eat.config.low),
            Self::Hunger(true) => i32::from(ui.eat.config.high),
            Self::Health(false) => i32::from(ui.combat.cfg.run_hp),
            Self::Health(true) => i32::from(ui.combat.cfg.log_hp),
            Self::Turn => ui.combat.cfg.power,
        }
    }
    fn set(self, ui: &mut Overlay, value: i32) {
        match self {
            Self::Hunger(false) => ui.eat.config.low = value as u8,
            Self::Hunger(true) => ui.eat.config.high = value as u8,
            Self::Health(false) => ui.combat.cfg.run_hp = value as u8,
            Self::Health(true) => ui.combat.cfg.log_hp = value as u8,
            Self::Turn => ui.combat.cfg.power = value,
        }
    }
}

#[derive(Default)]
pub(in crate::overlay) struct Editor {
    field: Option<Number>,
    digits: String,
    pub(in crate::overlay) error: String,
}
impl Editor {
    pub(in crate::overlay) fn active(&self) -> bool {
        self.field.is_some()
    }
    pub(in crate::overlay) fn start(&mut self, field: Number) {
        self.field = Some(field);
        self.error.clear();
        self.digits.clear();
    }
    pub(super) fn display(&self, ui: &Overlay, field: Number) -> (String, bool) {
        let editing = self.field == Some(field);
        let value = if editing && !self.digits.is_empty() {
            self.digits.clone()
        } else {
            field.value(ui).to_string()
        };
        let cursor = if editing && !matches!(ui.pressed, Some(Action::FoodTrack(..))) {
            "|"
        } else {
            ""
        };
        let suffix = if field == Number::Turn { "" } else { "%" };
        (format!("{value}{cursor}{suffix}"), editing)
    }
    pub(super) fn hint(&self) -> Option<&str> {
        if !self.error.is_empty() {
            return Some(self.error.as_str());
        }
        match self.field {
            Some(Number::Hunger(_)) => {
                Some("Type a percentage for all modes. Enter saves, Esc cancels.")
            }
            Some(_) => Some("Type a value. Enter saves, Esc cancels."),
            None => None,
        }
    }
}
pub(super) fn food_track(end: i32) -> (i32, i32) {
    let start = SIDE + 18 + 92;
    (start, end - 262 - start)
}
impl Overlay {
    pub(super) fn food_percent(&self, high: bool) -> i32 {
        let n = Number::Hunger(high);
        if self.number.field == Some(n)
            && let Ok(v) = self.number.digits.parse::<i32>()
        {
            return v.clamp(0, 100);
        }
        n.value(self)
    }
    pub(in crate::overlay) fn slide_food(&mut self, high: bool, end: i32, x: i32) {
        let n = Number::Hunger(high);
        let (left, width) = food_track(end);
        let (min, max) = n.bounds(self);
        let value = (((x - left) * 100 + width / 2) / width).clamp(min, max);
        self.number.start(n);
        self.number.digits = value.to_string();
    }

    pub(in crate::overlay) fn commit_number(&mut self) -> bool {
        let Some(field) = self.number.field.take() else {
            return true;
        };
        self.number.error.clear();
        let digits = std::mem::take(&mut self.number.digits);
        if digits.is_empty() {
            return true;
        }
        let (min, max) = field.bounds(self);
        let Some(value) = digits
            .parse::<i32>()
            .ok()
            .filter(|v| (min..=max).contains(v))
        else {
            self.number.error = format!("Enter {min}–{max}. Previous value kept.");
            return false;
        };
        if value != field.value(self) {
            field.set(self, value);
            if matches!(field, Number::Hunger(_)) {
                self.eat.save();
            } else {
                self.combat.result.clear();
                self.combat.save();
            }
        }
        true
    }
    pub(in crate::overlay) fn number_key(&mut self, key: u16) {
        let Some(field) = self.number.field else {
            return;
        };
        let digits = &mut self.number.digits;
        match key {
            VK_ESCAPE => self.number = Editor::default(),
            VK_BACK => {
                digits.pop();
            }
            VK_RETURN | VK_TAB => {
                if self.commit_number()
                    && key == VK_TAB
                    && let Some(next) = field.next()
                {
                    self.number.start(next);
                }
            }
            0x30..=0x39 | VK_NUMPAD0..=VK_NUMPAD9 if digits.len() < 4 => {
                digits.push((b'0' + (key % 16) as u8) as char)
            }
            _ => {}
        }
    }
}

#[test]
fn input_cancel_and_validation_leave_shared_settings_intact() {
    let mut ui = Overlay::new(null_mut(), null_mut(), 800).unwrap();
    ui.eat.config = crate::eat::Config::default();
    ui.combat.cfg = crate::combat::Config::default();
    for (field, value) in [
        (Number::Hunger(false), 80),
        (Number::Hunger(true), 30),
        (Number::Health(false), 10),
        (Number::Health(true), 80),
        (Number::Turn, 4001),
    ] {
        let old = field.value(&ui);
        ui.number.start(field);
        for n in value.to_string().bytes() {
            ui.number_key(u16::from(n));
        }
        assert!(!ui.commit_number());
        assert_eq!(field.value(&ui), old);
        ui.number.start(field);
        ui.number_key(VK_NUMPAD1);
        ui.number_key(VK_ESCAPE);
        assert!(ui.commit_number());
        assert_eq!(field.value(&ui), old);
    }
    ui.number.start(Number::Hunger(false));
    ui.number_key(VK_TAB);
    assert_eq!(ui.number.field, Some(Number::Hunger(true)));
}

#[test]
fn food_sliders_cannot_cross_or_write_during_a_drag() {
    let mut ui = Overlay::new(null_mut(), null_mut(), 800).unwrap();
    ui.eat.config = crate::eat::Config::default();
    for end in [W - 20, W - 31] {
        let (left, width) = food_track(end);
        for high in [false, true] {
            for pct in 0..=100 {
                ui.slide_food(high, end, left + (width * pct + 50) / 100);
                assert_eq!(
                    ui.food_percent(high),
                    if high { pct.max(31) } else { pct.min(79) }
                );
                assert_eq!((ui.eat.config.low, ui.eat.config.high), (30, 80));
            }
            ui.number_key(VK_ESCAPE);
            assert_eq!(ui.food_percent(high), if high { 80 } else { 30 });
        }
    }
}
