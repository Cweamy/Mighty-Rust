//! One continuous settings sheet. The shortcut strip, wheel and scrollbar all
//! move the same viewport. Controls use the same geometry for input and paint.
use super::widgets::*;
use super::*;
use crate::combat::LogMode as Critical;
use replay::Trigger;
use sidebar::rounded;

const X: i32 = SIDE + 18;
const R: i32 = W - 31;
const MID: i32 = (X + R) / 2;
const TOP: i32 = 126;
const BOTTOM: i32 = 422;
const VIEW: i32 = BOTTOM - TOP;
const FOOD: i32 = 120;
const COMBAT: i32 = FOOD + VIEW;
const ALERTS: i32 = COMBAT + VIEW;
const REPLAY_Y: i32 = ALERTS + 412;
const UPDATES: i32 = REPLAY_Y + 244;
const LIMIT: i32 = UPDATES;
const UPDATE_BUTTON: [i32; 3] = [X + 167, 73, 95];
const GROUPS: [(i32, &str); 5] = [
    (0, "General"),
    (FOOD, "Auto Eat"),
    (COMBAT, "Combat"),
    (ALERTS, "Notifications"),
    (REPLAY_Y, "Replay"),
];
const THUMB: i32 = VIEW * VIEW / (LIMIT + VIEW);
const TRACK_X: i32 = W - 21;
#[derive(Default)]
pub(in crate::overlay) struct Scroll {
    offset: i32,
    remainder: i32,
    grip: Option<i32>,
}
impl Scroll {
    pub(in crate::overlay) fn jump(&mut self, group: usize) {
        if let Some(&(y, _)) = GROUPS.get(group) {
            self.offset = y;
            self.remainder = 0;
        }
    }
    pub(in crate::overlay) fn updates(&mut self) {
        self.offset = UPDATES;
        self.remainder = 0;
    }
    fn selected(&self) -> usize {
        GROUPS
            .iter()
            .rposition(|&(y, _)| y <= self.offset + 56)
            .unwrap_or(0)
    }
    fn thumb(&self) -> i32 {
        TOP + (self.offset * (VIEW - THUMB) + LIMIT / 2) / LIMIT
    }
    pub(in crate::overlay) fn wheel(&mut self, delta: i32) {
        self.remainder += delta * 56;
        self.shift(-self.remainder / 120);
        self.remainder %= 120;
    }
    fn shift(&mut self, dy: i32) {
        self.offset = (self.offset + dy).clamp(0, LIMIT);
    }
    pub(in crate::overlay) fn keyboard(&mut self, key: u16) -> bool {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        match key {
            VK_UP => self.shift(-40),
            VK_DOWN => self.shift(40),
            VK_PRIOR => self.shift(40 - VIEW),
            VK_NEXT => self.shift(VIEW - 40),
            VK_HOME => self.jump(0),
            VK_END => self.updates(),
            _ => return false,
        }
        true
    }
    pub(in crate::overlay) fn dragging(&self) -> bool {
        self.grip.is_some()
    }
    pub(in crate::overlay) fn start(&mut self, y: i32) {
        let top = self.thumb();
        if (top..top + THUMB).contains(&y) {
            self.grip = Some(y - top);
        } else {
            self.shift(if y < top { 40 - VIEW } else { VIEW - 40 });
        }
    }
    pub(in crate::overlay) fn drag(&mut self, y: i32) {
        if let Some(grip) = self.grip {
            let track = VIEW - THUMB;
            self.offset = ((y - grip - TOP) * LIMIT + track / 2)
                .div_euclid(track)
                .clamp(0, LIMIT);
        }
    }
    pub(in crate::overlay) fn release(&mut self) {
        self.grip = None;
    }
}

fn controls(ui: &Overlay, mut put: impl FnMut(i32, i32, i32, Action, Style)) {
    use Action::*;
    use Style::*;
    let c = ui.combat.cfg;
    let p = &ui.prefs;
    if ui.eat.config.key != crate::eat::Config::default().key {
        put(R - 207, 51, 65, ResetKey, Button("Reset"));
    }
    put(R - 134, 51, 122, Bind, Field);
    if ui.eat.config.stop_key != crate::eat::Config::default().stop_key {
        put(R - 207, 91, 65, StopReset, Button("Reset"));
    }
    put(R - 134, 91, 122, StopBind, Field);
    if ui.eat.config.enabled[crate::solo::MODE] {
        put(
            MID - 70,
            FOOD + 119,
            140,
            TestFood,
            Button("Test food (Solo)"),
        );
    }
    food_row(ui, R, FOOD + 49, false, &mut put);
    food_row(ui, R, FOOD + 85, true, &mut put);
    for n in 0..8 {
        let (x, w) = if n % 2 == 0 {
            (X, MID - X - 1)
        } else {
            (MID + 1, R - MID - 1)
        };
        let (action, name, on) = if n == 0 {
            (
                AutoAll,
                "All modes",
                ui.eat.config.enabled.into_iter().all(|v| v),
            )
        } else {
            let i = n - 1;
            (Auto(i), MODES[i], ui.eat.config.enabled[i])
        };
        put(
            x,
            FOOD + 153 + (n / 2) as i32 * 36,
            w,
            action,
            Check(name, on),
        );
    }
    put(
        X,
        COMBAT + 49,
        R - X,
        EscapeToggle,
        Switch("Evasive maneuver", c.escape),
    );
    for (cy, log, value, def) in [
        (COMBAT + 85, Some(false), c.run_hp as i32, 80),
        (COMBAT + 121, None, c.power, 1500),
        (COMBAT + 229, Some(true), c.log_hp as i32, 10),
    ] {
        let step = |delta: i8| log.map_or(Power(delta as i32 * 100), |kind| CombatHp(kind, delta));
        if value != def {
            let both = match log {
                Some(true) => c.run_hp <= 10,
                Some(false) => c.log_hp >= 80,
                None => false,
            };
            put(
                R - 237,
                cy,
                81,
                step(0),
                Button(if both { "Reset both" } else { "Reset" }),
            );
        }
        let field = log.map_or(numbers::Number::Turn, numbers::Number::Health);
        put(R - 112, cy, 64, Number(field), Field);
        put(R - 148, cy, 31, step(-1), Button("−"));
        put(R - 43, cy, 31, step(1), Button("+"));
    }
    put(
        X,
        COMBAT + 157,
        R - X,
        PlayerListVideo,
        Switch("Player list video", ui.combat.roster.enabled),
    );
    for (i, mode) in [Critical::Off, Critical::Stop, Critical::Close]
        .into_iter()
        .enumerate()
    {
        let (x, w) = [(R - 282, 52), (R - 226, 99), (R - 123, 111)][i];
        put(
            x,
            COMBAT + 193,
            w,
            Action::LogMode(mode),
            Choice(mode.label(), mode == c.log),
        );
    }
    for (x, w, test, name) in combat_tests(X, R) {
        put(x, COMBAT + 271, w, CombatTest(test), Button(name));
    }
    if p.saved {
        put(R - 159, ALERTS + 51, 67, Clear, Button("Clear"));
    }
    put(
        R - 86,
        ALERTS + 51,
        74,
        Paste,
        Button(if p.saved { "Replace" } else { "Paste" }),
    );
    put(
        X,
        ALERTS + 91,
        R - X,
        MonitorToggle,
        Switch("Fatigue monitor", p.enabled),
    );
    if p.minutes != 30 {
        put(R - 325, ALERTS + 131, 62, ResetInterval, Button("Reset"));
    }
    put(R - 257, ALERTS + 131, 83, MonitorInterval, Field);
    put(
        R - 168,
        ALERTS + 131,
        73,
        MonitorNow(true),
        Button("Preview"),
    );
    put(
        R - 89,
        ALERTS + 131,
        77,
        MonitorNow(false),
        Button("Send now"),
    );
    put(
        X,
        ALERTS + 171,
        R - X,
        NotifyToggle,
        Switch("Discord event alerts", p.alerts),
    );
    for (row, pair) in [[0, 4], [1, 2], [3, 5], [6, 7]].into_iter().enumerate() {
        let y = ALERTS + [242, 278, 314, 381][row];
        for (col, i) in pair.into_iter().enumerate() {
            let (x, w) = if col == 0 {
                (X, MID - X - 1)
            } else {
                (MID + 1, R - MID - 1)
            };
            put(
                x,
                y,
                w,
                Event(i),
                Check(notifications::EVENTS[i], p.events & (1 << i) != 0),
            );
        }
    }
    if ui.replay.key.is_some() {
        put(R - 258, REPLAY_Y + 51, 62, ReplayClear, Button("Clear"));
    }
    put(R - 190, REPLAY_Y + 51, 178, ReplayBind, Field);
    for (i, (kind, name)) in Trigger::OPTIONS.into_iter().enumerate() {
        let (x, w) = [(R - 341, 47), (R - 290, 66), (R - 220, 99), (R - 117, 105)][i];
        put(
            x,
            REPLAY_Y + 91,
            w,
            ReplayTrigger(kind),
            Choice(name, ui.replay.trigger == kind),
        );
    }
    let on = ui.recorder.enabled();
    put(
        R - 86,
        REPLAY_Y + 206,
        74,
        Record,
        Button(if on { "Stop" } else { "Start" }),
    );
    if on {
        put(R - 181, REPLAY_Y + 206, 89, SaveClip, Button("Save clip"));
    }

    use updates::Command;
    let u = &ui.updates;
    if u.can_check() {
        if let Some(on) = u.background() {
            put(
                X,
                UPDATES + 51,
                R - X,
                Update(Command::Background),
                Switch("Check for stable updates on startup and daily", on),
            );
        } else {
            put(
                R - 155,
                UPDATES + 51,
                143,
                Update(Command::RetryPreference),
                Button("Retry loading"),
            );
        }
        put(
            R - 155,
            UPDATES + 95,
            143,
            Update(Command::Check),
            Button("Check for updates"),
        );
    } else if u.prompt().is_some() {
        put(
            X + 12,
            UPDATES + 213,
            186,
            Update(Command::Accept),
            Choice("Download", true),
        );
        put(
            X + 210,
            UPDATES + 213,
            88,
            Update(Command::Later),
            Button("Later"),
        );
    } else if u.folder().is_some() {
        if ui.idle_for_relaunch() || ui.pressed == Some(Update(Command::Install)) {
            put(
                X + 12,
                UPDATES + 260,
                186,
                Update(Command::Install),
                Choice("Replace and restart", true),
            );
        }
        put(
            X + 210,
            UPDATES + 260,
            88,
            Update(Command::Later),
            Button("Later"),
        );
    } else if u.notice().is_some() {
        put(
            R - 100,
            UPDATES + 260,
            88,
            Update(Command::Later),
            Button("Done"),
        );
    } else if u.cancellable() {
        put(
            R - 100,
            UPDATES + 213,
            88,
            Update(Command::Later),
            Button("Cancel"),
        );
    }
}

fn anchors() -> impl Iterator<Item = (usize, i32, i32, &'static str)> {
    let edges = [X, X + 90, X + 184, X + 273, X + 409, R];
    GROUPS
        .iter()
        .enumerate()
        .map(move |(i, &(_, s))| (i, edges[i], edges[i + 1] - edges[i], s))
}
pub(super) fn hit(ui: &Overlay, x: i32, y: i32) -> Option<Action> {
    let [a, cy, w] = UPDATE_BUTTON;
    if (a..a + w).contains(&x) && (cy - 14..cy + 14).contains(&y) {
        return Some(Action::ShowUpdates);
    }
    if (93..123).contains(&y) {
        return anchors()
            .find(|&(_, a, w, _)| (a..a + w).contains(&x))
            .map(|(i, ..)| Action::Jump(i));
    }
    if !(TOP..BOTTOM).contains(&y) {
        return None;
    }
    if (TRACK_X - 6..TRACK_X + 9).contains(&x) {
        return Some(Action::Scrollbar);
    }
    let y = y - TOP + ui.scrolling.offset;
    let mut result = None;
    controls(ui, |a, cy, w, action, style| {
        let b = cy - style.height() / 2;
        if (a..a + w).contains(&x) && (b..b + style.height()).contains(&y) {
            result = Some(action);
        }
    });
    result
}

fn help(ui: &Overlay) -> &str {
    use Action::*;
    let c = &ui.combat;
    let p = &ui.prefs;
    if let Some(hint) = ui.number.hint() {
        return hint;
    }
    if ui.replay.binding {
        return if ui.replay.message.is_empty() {
            "Press your recorder shortcut. Esc cancels."
        } else {
            ui.replay.message
        };
    }
    if ui.stop_binding {
        return "Press a key. Backspace selects Any key. Esc cancels.";
    }
    if ui.eat.binding {
        return "Press the key that opens your inventory. Esc cancels.";
    }
    if p.editing.is_some() {
        return "Enter 1–1440 minutes, then press Enter.";
    }
    if ui.hot == Some(ShowUpdates) || ui.scrolling.offset >= UPDATES - 80 {
        return "Checks contact GitHub without sending your settings.";
    }
    if ui.food_report && !ui.solo.message.is_empty() {
        return &ui.solo.message;
    }
    let group = match ui.hot {
        Some(TestFood) => return "Run one food test using Solo Durability slots 2–0.",
        Some(StopBind | StopReset) => return "Esc always stops training. Reset restores Space.",
        Some(Bind | ResetKey) => return "Use the same inventory key as Roblox.",
        Some(EscapeToggle) => return "Run when under attack and below the chosen HP.",
        Some(Power(_)) => return "Increase turn power for lower mouse sensitivity.",
        Some(PlayerListVideo) => return "Record the player list once during an escape.",
        Some(LogMode(Critical::Close)) => {
            return "Close Roblox at critical HP only while under attack.";
        }
        Some(LogMode(Critical::Stop)) => {
            return "Stop training at critical HP and leave Roblox open.";
        }
        Some(CombatTest(_)) => return "Runs live in Roblox. Press Esc to stop.",
        Some(
            AutoAll
            | Auto(_)
            | FoodTrack(..)
            | Threshold(..)
            | Reset(_)
            | Number(numbers::Number::Hunger(_)),
        ) => 1,
        Some(CombatHp(..) | LogMode(_) | Number(_)) => 2,
        Some(
            Paste | Clear | NotifyToggle | MonitorToggle | MonitorInterval | ResetInterval
            | MonitorNow(_) | Event(_),
        ) => 3,
        Some(ReplayBind | ReplayClear | ReplayTrigger(_) | Record | SaveClip) => 4,
        _ => ui.scrolling.selected(),
    };
    match group {
        0 => "Scroll or choose a section above.",
        2 if !c.result.is_empty() => &c.result,
        2 if !c.roster.status.is_empty() => &c.roster.status,
        1 => "Food percentages apply to all modes. Each switch is independent.",
        2 => "Combat actions are skipped during Solo Durability.",
        3 if !p.message.is_empty() => p.message,
        3 if !p.status.is_empty() => &p.status,
        3 => match ui.hot {
            Some(MonitorNow(true)) => "Open a local preview of the fatigue crop and game image.",
            Some(MonitorNow(false)) => "Send the current monitor images to Discord now.",
            Some(MonitorToggle | MonitorInterval | ResetInterval) => {
                "Update one Discord message at this interval while farming."
            }
            Some(Paste | Clear) => "Copy the webhook URL in Discord, then paste it here.",
            _ => "Select events, then turn on Discord event alerts.",
        },
        _ if !ui.replay.message.is_empty() => ui.replay.message,
        _ if !ui.recorder.message.is_empty() => ui.recorder.message,
        _ => "Choose when to send your recorder’s save shortcut.",
    }
}

pub(super) unsafe fn draw(ui: &Overlay, dc: HDC) {
    let y = |v| TOP + v - ui.scrolling.offset;
    let p = &ui.prefs;
    text(dc, X, 73, "Macro settings", 21, TEXT);
    right(dc, R, 74, instance::build_label(), 12, MUTED);
    let label = if ui.updates.has_update() {
        "Update found"
    } else if ui.updates.folder().is_some() {
        "Ready"
    } else {
        "Updates"
    };
    paint_control(
        dc,
        ui,
        UPDATE_BUTTON,
        Action::ShowUpdates,
        Style::Button(label),
    );
    rounded(dc, [X, 93, R - X, 30], 6, BG, CARD);
    for (i, a, w, s) in anchors() {
        segment_button(
            dc,
            [a, 108, w],
            s,
            ui.scrolling.offset < UPDATES - 80 && ui.scrolling.selected() == i,
            ui.hot == Some(Action::Jump(i)),
        );
    }
    let saved = SaveDC(dc);
    IntersectClipRect(dc, X, TOP, R, BOTTOM);
    let heading = |cy, icon, name: &str| {
        sidebar::draw_icon(dc, X + 1, y(cy), icon, BG, ACCENT);
        text(dc, X + 24, y(cy), name, 16, TEXT);
    };
    let card = |top, h, rows: &[i32]| {
        rounded(dc, [X, y(top), R - X, h], 7, BG, CARD);
        for offset in rows {
            fill(dc, X + 12, y(top + offset), R - X - 24, 1, LINE);
        }
    };
    if y(FOOD) > TOP {
        heading(15, 8, "Controls");
        card(31, 80, &[40]);
        text(dc, X + 12, y(51), "Inventory key", 14, TEXT);
        text(dc, X + 12, y(91), "Stop training", 14, TEXT);
    }
    if y(FOOD) < BOTTOM && y(COMBAT) > TOP {
        heading(FOOD + 15, 11, "Auto Eat");
        right(dc, R - 2, y(FOOD + 15), "Shared percentages", 12, MUTED);
        card(FOOD + 31, 72, &[36]);
        food_labels(dc, X, y(FOOD + 49), false);
        food_labels(dc, X, y(FOOD + 85), true);
        text(dc, X + 2, y(FOOD + 119), "Enabled by mode", 14, TEXT);
        let count = ui.eat.config.enabled.iter().filter(|&&on| on).count();
        right(
            dc,
            R - 3,
            y(FOOD + 119),
            &format!("{count} of 7"),
            13,
            MUTED,
        );
        card(FOOD + 135, 144, &[36, 72, 108]);
        fill(dc, MID, y(FOOD + 141), 1, 132, LINE);
    }
    if y(COMBAT) < BOTTOM && y(ALERTS) > TOP {
        heading(COMBAT + 15, 9, "Combat");
        card(COMBAT + 31, 216, &[36, 72, 108, 144, 180]);
        for (pos, name) in [(85, "Run at HP"), (121, "Turn power"), (229, "Critical HP")] {
            text(dc, X + 12, y(COMBAT + pos), name, 14, TEXT);
        }
        text(dc, X + 12, y(COMBAT + 193), "Combat log", 14, TEXT);
    }
    if y(ALERTS) < BOTTOM && y(REPLAY_Y) > TOP {
        heading(ALERTS + 15, 10, "Notifications");
        card(ALERTS + 31, 160, &[40, 80, 120]);
        text(dc, X + 12, y(ALERTS + 51), "Discord webhook", 14, TEXT);
        text(
            dc,
            X + 147,
            y(ALERTS + 51),
            if p.saved { "Saved" } else { "Not set" },
            13,
            MUTED,
        );
        text(dc, X + 12, y(ALERTS + 131), "Interval", 14, TEXT);
        text(dc, X + 2, y(ALERTS + 207), "While farming", 14, MUTED);
        card(ALERTS + 224, 108, &[36, 72]);
        text(dc, X + 2, y(ALERTS + 347), "On leave", 14, MUTED);
        card(ALERTS + 363, 36, &[]);
        for (dy, h) in [(230, 96), (369, 24)] {
            fill(dc, MID, y(ALERTS + dy), 1, h, LINE);
        }
    }
    if y(REPLAY_Y) < BOTTOM {
        heading(REPLAY_Y + 15, 7, "Instant replay");
        card(REPLAY_Y + 31, 80, &[40]);
        text(dc, X + 12, y(REPLAY_Y + 51), "Recorder shortcut", 14, TEXT);
        text(dc, X + 12, y(REPLAY_Y + 91), "Save on", 14, TEXT);
        text(
            dc,
            X + 2,
            y(REPLAY_Y + 130),
            "Turn on Instant Replay in NVIDIA or another recorder, then bind Save.",
            13,
            MUTED,
        );
        text(dc, X + 2, y(REPLAY_Y + 170), "Local recorder", 16, TEXT);
        card(REPLAY_Y + 186, 40, &[]);
        text(dc, X + 12, y(REPLAY_Y + 206), "15 s buffer", 14, TEXT);
        text(
            dc,
            X + 106,
            y(REPLAY_Y + 206),
            &ui.recorder.status(),
            13,
            MUTED,
        );
    }
    if y(UPDATES) < BOTTOM {
        let u = &ui.updates;
        heading(UPDATES + 15, 0, "App updates");
        right(
            dc,
            R - 2,
            y(UPDATES + 15),
            concat!("Installed v", env!("CARGO_PKG_VERSION")),
            13,
            MUTED,
        );
        card(UPDATES + 31, 86, &[41]);
        if !u.can_check() || u.background().is_none() {
            let mode = match u.background() {
                _ if !u.enabled() => "Automatic checks unavailable",
                None => "Automatic check setting unknown",
                Some(true) => "Automatic checks on",
                Some(false) => "Automatic checks off",
            };
            text(dc, X + 12, y(UPDATES + 51), mode, 14, MUTED);
        }
        text(dc, X + 12, y(UPDATES + 95), u.status(), 13, TEXT);
        if let Some((version, notes)) = u.prompt() {
            card(UPDATES + 125, 116, &[]);
            text(
                dc,
                X + 12,
                y(UPDATES + 146),
                &format!("Stable release {version}"),
                14,
                TEXT,
            );
            // DrawTextW treats a single ampersand as a keyboard mnemonic.
            text(
                dc,
                X + 12,
                y(UPDATES + 175),
                &notes.replace('&', "&&"),
                11,
                MUTED,
            );
        } else if let Some(version) = u.notice() {
            card(UPDATES + 125, 155, &[]);
            text(
                dc,
                X + 12,
                y(UPDATES + 146),
                &format!("Stable release {version}"),
                14,
                TEXT,
            );
            text(
                dc,
                X + 12,
                y(UPDATES + 175),
                "Visit the official Releases page in your browser.",
                13,
                MUTED,
            );
            text(
                dc,
                X + 12,
                y(UPDATES + 202),
                "https://github.com/Cweamy/Mighty-Rust/releases",
                14,
                TEXT,
            );
            text(
                dc,
                X + 12,
                y(UPDATES + 231),
                "Version information only. This build cannot verify downloads.",
                13,
                MUTED,
            );
        } else if let Some(version) = u.ready_version() {
            card(UPDATES + 125, 155, &[]);
            text(
                dc,
                X + 12,
                y(UPDATES + 146),
                &format!("{version}  ·  Download verified"),
                15,
                TEXT,
            );
            text(
                dc,
                X + 12,
                y(UPDATES + 178),
                "Replace this EXE and reopen Cream's Macro.",
                14,
                TEXT,
            );
            text(
                dc,
                X + 12,
                y(UPDATES + 203),
                "Settings stay in place. The old EXE is kept as a .bak file.",
                13,
                MUTED,
            );
            if !ui.idle_for_relaunch()
                && ui.pressed != Some(Action::Update(updates::Command::Install))
            {
                text(
                    dc,
                    X + 12,
                    y(UPDATES + 230),
                    "Stop training and finish active tasks first.",
                    13,
                    ACCENT,
                );
            }
        } else if u.enabled() {
            text(
                dc,
                X + 2,
                y(UPDATES + 145),
                "Checks contact GitHub. Your choice is saved on this PC.",
                13,
                MUTED,
            );
            text(
                dc,
                X + 2,
                y(UPDATES + 170),
                "Version checks never install or run software.",
                13,
                MUTED,
            );
        }
    }
    controls(ui, |x, cy, w, a, style| {
        let screen = y(cy);
        let h = style.height();
        if screen + h / 2 >= TOP && screen - h / 2 < BOTTOM {
            paint_control(dc, ui, [x, screen, w], a, style);
        }
    });
    RestoreDC(dc, saved);
    rounded(dc, [TRACK_X, TOP, 4, VIEW], 2, BG, CARD);
    rounded(
        dc,
        [TRACK_X - 1, ui.scrolling.thumb(), 6, THUMB],
        3,
        BG,
        if ui.hot == Some(Action::Scrollbar) || ui.scrolling.dragging() {
            ACCENT
        } else {
            0x676362
        },
    );
    fill(dc, X, 425, R - X, 1, LINE);
    centered_label(dc, MID, 441, R - X, help(ui), 13, MUTED);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scroll_clamps_and_keeps_partial_wheel_ticks() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let mut s = Scroll::default();
        for _ in 0..120 {
            s.wheel(-1);
        }
        assert_eq!(s.offset, 56);
        s.keyboard(VK_HOME);
        assert_eq!(s.thumb(), TOP);
        assert!(!s.keyboard(VK_A));
        s.start(TOP + 9);
        s.drag(600);
        assert_eq!(s.thumb() + THUMB, BOTTOM);
        s.drag(-120);
        assert_eq!(s.offset, 0);
        s.release();
        s.drag(370);
        assert_eq!(s.offset, 0);
        s.start(BOTTOM - 5);
        assert_eq!(s.offset, VIEW - 40);
        s.keyboard(VK_END);
        assert_eq!(s.selected(), 4);
        s.wheel(-120);
        assert_eq!(s.offset, LIMIT);
        s.keyboard(VK_PRIOR);
        assert_eq!(s.offset, LIMIT - VIEW + 40);
        for (i, (v, _)) in GROUPS.into_iter().enumerate() {
            s.jump(i);
            assert_eq!(s.offset, v);
            assert_eq!(s.selected(), i);
        }
    }

    #[test]
    fn update_consent_and_x_press_use_the_visible_controls() {
        use updates::Command;
        let mut ui = Overlay::new(null_mut(), 800).unwrap();
        ui.open = true;
        ui.animating = false;
        ui.startup = false;
        ui.config_open = true;
        ui.scrolling.updates();
        ui.updates = updates::Session::notice_fixture();
        assert_eq!(ui.hit(X + 40, TOP + 213), None);
        assert_eq!(
            ui.hit(R - 60, TOP + 260),
            Some(Action::Update(Command::Later))
        );
        controls(&ui, |_, _, _, action, _| {
            assert_ne!(action, Action::Update(Command::Accept))
        });
        ui.updates = updates::Session::signed_prompt_fixture();
        assert_eq!(
            ui.hit(X + 40, TOP + 213),
            Some(Action::Update(Command::Accept))
        );
        assert_eq!(
            ui.hit(X + 245, TOP + 213),
            Some(Action::Update(Command::Later))
        );
        ui.updates.begin_fixture_download();
        ui.updates.deliver_fixture_ready();
        assert_eq!(
            ui.hit(X + 40, TOP + 260),
            Some(Action::Update(Command::Install))
        );
        ui.pressed = ui.press(X + 40, TOP + 260);
        assert_eq!(ui.hit(X + 40, TOP + 260), ui.pressed);
        ui.pressed = None;
        ui.updates = updates::Session::signed_prompt_fixture();
        ui.updates.begin_fixture_download();
        ui.pressed = ui.press(26, TITLE / 2);
        assert_eq!(ui.pressed, Some(Action::Close));
        ui.updates.deliver_fixture_ready();
        assert!(ui.updates.folder().is_none());
        assert_eq!(ui.updates.status(), "Cancelled.");
        // The release still matches X and cannot publish a late result.
        assert_eq!(ui.hit(26, TITLE / 2), ui.pressed);
        ui.updates.close_pressed();
        assert!(ui.updates.folder().is_none());
    }

    #[test]
    fn releasing_close_outside_during_load_offers_retry_and_manual_check() {
        use updates::Command;
        let mut ui = Overlay::new(null_mut(), 800).unwrap();
        ui.open = true;
        ui.animating = false;
        ui.startup = false;
        ui.config_open = true;
        ui.scrolling.updates();
        ui.updates = updates::Session::loading_fixture();
        ui.pressed = ui.press(26, TITLE / 2);
        assert_eq!(ui.pressed, Some(Action::Close));
        ui.updates.deliver_fixture_opt_in();
        assert_ne!(ui.hit(R - 75, TOP + 51), ui.pressed);
        ui.pressed = None;
        assert_eq!(ui.updates.background(), None);
        assert_eq!(ui.hit(X + 20, TOP + 51), None);
        assert_eq!(
            ui.hit(R - 75, TOP + 51),
            Some(Action::Update(Command::RetryPreference))
        );
        assert_eq!(
            ui.hit(R - 75, TOP + 95),
            Some(Action::Update(Command::Check))
        );
    }

    #[test]
    fn settings_match_hitboxes_at_all_scroll_positions() {
        let mut ui = Overlay::new(null_mut(), 800).unwrap();
        ui.open = true;
        ui.animating = false;
        ui.startup = false;
        ui.config_open = true;
        ui.prefs.saved = true;
        ui.prefs.minutes = 5;
        ui.combat.cfg.run_hp = 75;
        ui.combat.cfg.log_hp = 20;
        ui.combat.cfg.power = 3500;
        ui.eat.config.key = 0xde;
        ui.scrolling.updates();
        assert_eq!(ui.hit(R - 75, TOP + 95), None);
        assert_eq!(ui.hit(X + 20, TOP + 51), None);
        ui.updates = updates::Session::fixture();
        let mut actions = Vec::new();
        controls(&ui, |x, y, w, a, style| {
            actions.push((x, y, w, a, style.height()))
        });
        assert!(actions.len() >= 40);
        assert_eq!(ui.hit(X + 210, 73), Some(Action::ShowUpdates));
        ui.scrolling.updates();
        assert_eq!(
            ui.hit(R - 75, TOP + 95),
            Some(Action::Update(updates::Command::Check))
        );
        assert_eq!(
            ui.hit(X + 20, TOP + 51),
            Some(Action::Update(updates::Command::Background))
        );
        assert_eq!(ui.hit(X + 20, TOP + 213), None);
        for (i, x, w, _) in anchors() {
            assert_eq!(ui.hit(x + w / 2, 107), Some(Action::Jump(i)));
        }
        for offset in (0..=LIMIT).step_by(7).chain(GROUPS.map(|(v, _)| v)) {
            ui.scrolling.offset = offset;
            for &(x, cy, w, a, h) in &actions {
                let y = TOP + cy - offset;
                if (TOP..BOTTOM).contains(&y) {
                    for col in [x, x + w / 2, x + w - 1] {
                        assert_eq!(
                            ui.hit(col, y),
                            Some(a),
                            "offset {offset}, position {col} {y}"
                        );
                    }
                    for row in [y - h / 2, y + h / 2 - 1] {
                        if (TOP..BOTTOM).contains(&row) {
                            assert_eq!(ui.hit(x + w / 2, row), Some(a));
                        }
                    }
                }
            }
            for y in [TOP - 1, BOTTOM, BOTTOM + 18] {
                assert_eq!(ui.hit(R - 15, y), None);
            }
        }
        ui.scrolling.jump(2);
        for &(_, cy, _, a, h) in &actions {
            if matches!(a, Action::CombatTest(_)) {
                assert!(cy - COMBAT + h / 2 <= VIEW, "test hidden by the footer");
            }
        }
    }
}
