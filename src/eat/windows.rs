use super::vision::*;
use crate::*;
use windows_sys::Win32::{Foundation::POINT, UI::Input::KeyboardAndMouse::*};

pub fn capture(game: HWND) -> Option<Frame> {
    // Reuse one window bitmap per calling thread. Never share a desktop sample
    // or a scaled recording frame with inventory, calibration or payment checks.
    thread_local! {
        static CAPTURE:std::cell::RefCell<crate::recording::capture::Capture> = std::cell::RefCell::default();
    }
    CAPTURE.with(|slot| {
        slot.try_borrow_mut()
            .ok()?
            .exact_frame(game)
            .map(Frame::from_bgra)
    })
}
// Avoid asking Roblox to repaint via PrintWindow during repeated HUD polls.
// Keep these desktop pixels separate from inventory and payment checks.
pub(crate) fn visible_hud(game: HWND) -> Option<Frame> {
    use crate::recording::capture::{Area, Capture};
    thread_local! {
        static HUD: std::cell::RefCell<Capture> = std::cell::RefCell::default();
    }
    HUD.with(|slot| {
        slot.try_borrow_mut()
            .ok()?
            .client_region(game, Area::CLIENT)
            .map(Frame::from_bgra)
    })
}

pub fn ready(game: HWND) -> bool {
    unsafe {
        GetForegroundWindow() == game
            && IsIconic(game) == 0
            && is_player(game)
            && [
                VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_LBUTTON, VK_RBUTTON,
            ]
            .iter()
            .all(|&v| GetAsyncKeyState(v as i32) >= 0)
    }
}
pub(crate) const MACRO_INPUT: usize = 0x434d4143;
// Track only keyboard events successfully submitted by this macro thread.
// A rejected key-up remains pending for the next stop/idle cleanup pass.
#[derive(Default)]
struct HeldKeys(Vec<KEYBDINPUT>);
impl HeldKeys {
    fn record(&mut self, events: &[INPUT]) {
        for event in events {
            if event.r#type != INPUT_KEYBOARD {
                continue;
            }
            let k = unsafe { event.Anonymous.ki };
            if k.dwExtraInfo != MACRO_INPUT {
                continue;
            }
            self.0.retain(|old| {
                old.wScan != k.wScan
                    || old.wVk != k.wVk
                    || (old.dwFlags ^ k.dwFlags) & KEYEVENTF_EXTENDEDKEY != 0
            });
            if k.dwFlags & KEYEVENTF_KEYUP == 0 {
                self.0.push(k);
            }
        }
    }
    fn releases(&self) -> Vec<INPUT> {
        self.0
            .iter()
            .rev()
            .map(|k| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        dwFlags: k.dwFlags | KEYEVENTF_KEYUP,
                        ..*k
                    },
                },
            })
            .collect()
    }
}
thread_local! {static HELD:std::cell::RefCell<HeldKeys>=Default::default();}
pub(crate) fn send_batch(events: &[INPUT]) -> u32 {
    let n = unsafe {
        SendInput(
            events.len() as u32,
            events.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    };
    HELD.with(|held| held.borrow_mut().record(&events[..n as usize]));
    n
}
pub(crate) fn release_held_keys() {
    let ups = HELD.with(|keys| keys.borrow().releases());
    if !ups.is_empty() {
        send_batch(&ups);
    }
}
pub(crate) fn send(input: INPUT) -> bool {
    send_batch(&[input]) == 1
}

#[test]
fn stop_releases_only_outstanding_macro_keys_and_retries_partial_release() {
    let mut keys = HeldKeys::default();
    let pair = [
        crate::combat::movement_input(VK_S, true),
        crate::combat::movement_input(VK_W, true),
    ];
    keys.record(&pair[..1]);
    let ups = keys.releases();
    assert_eq!(ups.len(), 1);
    let s = unsafe { ups[0].Anonymous.ki };
    assert_eq!(s.wScan, unsafe { pair[0].Anonymous.ki.wScan });
    assert_ne!(s.dwFlags & KEYEVENTF_KEYUP, 0);
    keys.record(&pair);
    keys.record(&[
        crate::combat::movement_input(VK_Q, true),
        crate::combat::movement_input(VK_Q, false),
    ]);
    let ups = keys.releases();
    assert_eq!(ups.len(), 2);
    keys.record(&ups[..1]);
    assert_eq!(keys.releases().len(), 1);
    keys.record(&ups[1..]);
    assert!(keys.releases().is_empty());
}

use std::time::Instant;

fn key_event(scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wScan: scan,
                dwExtraInfo: MACRO_INPUT,
                dwFlags: KEYEVENTF_SCANCODE | flags,
                ..Default::default()
            },
        },
    }
}

pub(crate) fn mouse_event(flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

pub(crate) fn fast_press(game: HWND, (x, y): Point) -> Option<POINT> {
    if !ready(game) || !dimensions(game).is_ok_and(|d| d.0 == FALLBACK) {
        return None;
    }
    let mut pos = POINT { x, y };
    let mut actual = POINT::default();
    unsafe {
        if ClientToScreen(game, &mut pos) == 0 || WindowFromPoint(pos) != game {
            return None;
        }
        if (!crate::combat::absolute_move(pos)
            || GetCursorPos(&mut actual) == 0
            || actual.x != pos.x
            || actual.y != pos.y)
            && SetCursorPos(pos.x, pos.y) == 0
        {
            return None;
        }
        if GetCursorPos(&mut actual) == 0
            || actual.x != pos.x
            || actual.y != pos.y
            || WindowFromPoint(actual) != game
            || !ready(game)
        {
            return None;
        }
        // The relative move refreshes Roblox's aim. Queue the press in
        // the same call so nothing can interleave between the two events.
        let pair = [
            mouse_event(MOUSEEVENTF_MOVE),
            mouse_event(MOUSEEVENTF_LEFTDOWN),
        ];
        if SendInput(2, pair.as_ptr(), size_of::<INPUT>() as i32) != 2 {
            return None;
        }
        Some(pos)
    }
}

fn move_cursor(point: POINT) -> bool {
    // Roblox needs actual movement events for dragging. Fall back for monitors
    // outside the primary screen's absolute coordinate range.
    crate::combat::absolute_move(point) || unsafe { SetCursorPos(point.x, point.y) != 0 }
}

// Leave enough time for Roblox to register pickup and drop. Each move
// refreshes the in-game pointer separately from the Windows cursor.
const DRAG_AIM_MS: u64 = 65;
const DRAG_GRAB_MS: u64 = 65;
const DRAG_STEPS: u8 = 6;
const DRAG_STEP_MS: u64 = 15;
const DRAG_DROP_MS: u64 = 60;
const DRAG_RESTORE_MS: u64 = 32;

fn move_drag(point: POINT) -> bool {
    move_cursor(point) && send(mouse_event(MOUSEEVENTF_MOVE))
}

#[derive(Clone, Copy, PartialEq)]
enum Buy {
    Preview,
    Tool,
    Button,
}
impl Buy {
    fn nudge(self) -> Duration {
        Duration::from_millis(if self == Self::Button { 6 } else { 40 })
    }
    fn settle(self) -> Duration {
        Duration::from_millis(if self == Self::Button { 14 } else { 80 })
    }
}
enum Step {
    KeyUp(u16),
    PunchUp(u32),
    NudgeBuy(Buy),
    ReturnBuy(Buy),
    AimBuy {
        kind: Buy,
        retry: bool,
        refreshed: bool,
    },
    Press,
    Drag(u8),
    Release,
    RestoreCursor,
    Done,
}

impl Step {
    fn needs_drag_check(&self, has_destination: bool) -> bool {
        has_destination && matches!(self, Self::Press)
    }
}

// Keep the cursor over the game during a burst, then restore it once.
// Repeated trips back to a toolbar can send alternate clicks to the wrong spot.
pub(super) struct MealCursor {
    game: HWND,
    saved: POINT,
    aim: POINT,
}
const BITE_HOLD_MS: u64 = 24;
impl MealCursor {
    pub(super) fn click(game: HWND, cursor: &mut Option<Self>) -> Option<Pending> {
        let mut saved = POINT::default();
        if cursor.is_none() && unsafe { GetCursorPos(&mut saved) } == 0 {
            return None;
        }
        let press = Pending::press_at(game, (400, 310), BITE_HOLD_MS)?;
        if let Some(c) = cursor {
            c.aim = press.from;
        } else {
            *cursor = Some(Self {
                game,
                saved,
                aim: press.from,
            });
        }
        Some(press)
    }
}
impl Drop for MealCursor {
    fn drop(&mut self) {
        let mut position = POINT::default();
        unsafe {
            if GetForegroundWindow() == self.game
                && GetCursorPos(&mut position) != 0
                && position.x == self.aim.x
                && position.y == self.aim.y
            {
                SetCursorPos(self.saved.x, self.saved.y);
            }
        }
    }
}

// Each timer tick performs at most one action, keeping the UI message pump free.
pub struct Pending {
    step: Step,
    due: Instant,
    saved: POINT,
    from: POINT,
    to: Option<POINT>,
}
impl Pending {
    pub(crate) fn fast_station(game: HWND, spot: Point) -> Option<Self> {
        Self::press_at(game, spot, 5)
    }
    pub(crate) fn toggle_tool(game: HWND) -> Option<Self> {
        Self::press_at(game, (400, 310), 30)
    }
    fn press_at(game: HWND, spot: Point, hold_ms: u64) -> Option<Self> {
        let point = fast_press(game, spot)?;
        Some(Self {
            step: Step::PunchUp(MOUSEEVENTF_LEFTUP),
            due: Instant::now() + Duration::from_millis(hold_ms),
            saved: point,
            from: point,
            to: None,
        })
    }
    pub fn punch(game: HWND, heavy: bool) -> Option<Self> {
        let mut point = POINT { x: 400, y: 255 };
        let (down, up) = if heavy {
            (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)
        } else {
            (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)
        };
        unsafe {
            let mut actual = POINT::default();
            if !ready(game)
                || ClientToScreen(game, &mut point) == 0
                || WindowFromPoint(point) != game
                || SetCursorPos(point.x, point.y) == 0
                || GetCursorPos(&mut actual) == 0
                || WindowFromPoint(actual) != game
                || !ready(game)
                || !send(mouse_event(down))
            {
                return None;
            }
        }
        Some(Self {
            step: Step::PunchUp(up),
            due: Instant::now() + Duration::from_millis(30),
            saved: point,
            from: point,
            to: None,
        })
    }
    pub fn key(game: HWND, code: u16) -> Option<Self> {
        Self::tap(game, code, 52)
    }
    pub(crate) fn treadmill_key(game: HWND, key: u8) -> Option<Self> {
        if !matches!(key, b'W' | b'A' | b'S' | b'D')
            || unsafe { GetAsyncKeyState(i32::from(key)) } < 0
        {
            return None;
        }
        Self::tap(game, u16::from(key), 26)
    }
    fn tap(game: HWND, code: u16, hold_ms: u64) -> Option<Self> {
        let scan = unsafe { MapVirtualKeyW(code as u32, MAPVK_VK_TO_VSC) } as u16;
        if scan == 0 || !ready(game) || !send(key_event(scan, 0)) {
            return None;
        }
        Some(Self {
            step: Step::KeyUp(scan),
            due: Instant::now() + Duration::from_millis(hold_ms),
            saved: POINT::default(),
            from: POINT::default(),
            to: None,
        })
    }
    pub(super) fn drag(game: HWND, from: Point, to: Point) -> Option<Self> {
        Self::mouse(game, from, Some(to))
    }
    fn mouse(game: HWND, start: Point, end: Option<Point>) -> Option<Self> {
        if !ready(game) {
            return None;
        }
        unsafe {
            let mut saved = POINT::default();
            let mut origin = POINT::default();
            if GetCursorPos(&mut saved) == 0 || ClientToScreen(game, &mut origin) == 0 {
                return None;
            }
            let absolute = |(x, y): Point| POINT {
                x: x + origin.x,
                y: y + origin.y,
            };
            let from = absolute(start);
            let to = end.map(absolute);
            if WindowFromPoint(from) != game
                || to.is_some_and(|p| WindowFromPoint(p) != game)
                || !(if to.is_some() {
                    move_drag(from)
                } else {
                    move_cursor(from)
                })
            {
                return None;
            }
            Some(Self {
                step: Step::Press,
                due: Instant::now()
                    + Duration::from_millis(if to.is_some() { DRAG_AIM_MS } else { 24 }),
                saved,
                from,
                to,
            })
        }
    }
    pub(crate) fn aiming_at_button(&self) -> bool {
        matches!(
            self.step,
            Step::NudgeBuy(Buy::Button)
                | Step::ReturnBuy(Buy::Button)
                | Step::AimBuy {
                    kind: Buy::Button,
                    ..
                }
        )
    }
    pub(crate) fn ready_to_buy(&self) -> bool {
        matches!(
            self.step,
            Step::AimBuy {
                kind: Buy::Tool,
                refreshed: true,
                ..
            }
        )
    }
    pub fn aimed_at(&self, point: POINT) -> bool {
        self.from.x == point.x && self.from.y == point.y
    }
    pub fn buy(game: HWND, spot: Point, preview: bool) -> Option<Self> {
        Self::aim_purchase(game, spot, if preview { Buy::Preview } else { Buy::Tool })
    }
    // Fixed UI targets use the weight selector's move, nudge, return,
    // refresh and settle before sending a 22 ms left click.
    pub(crate) fn button(game: HWND, spot: Point) -> Option<Self> {
        Self::aim_purchase(game, spot, Buy::Button)
    }
    fn aim_purchase(game: HWND, spot: Point, kind: Buy) -> Option<Self> {
        let mut p = Self::mouse(game, spot, None)?;
        p.step = Step::NudgeBuy(kind);
        p.due = Instant::now() + kind.nudge();
        Some(p)
    }
    fn release(&mut self) -> bool {
        let up = match self.step {
            Step::KeyUp(scan) => key_event(scan, KEYEVENTF_KEYUP),
            Step::PunchUp(up) => mouse_event(up),
            Step::Drag(_) | Step::Release => mouse_event(MOUSEEVENTF_LEFTUP),
            _ => return true,
        };
        if !send(up) {
            return false;
        }
        self.step = Step::Done;
        true
    }
    pub(super) fn aiming_drag(&self) -> bool {
        self.step.needs_drag_check(self.to.is_some())
    }
    pub fn poll(&mut self, game: HWND) -> Option<bool> {
        self.poll_checked(game, None::<fn(Point, Point) -> bool>)
    }
    pub(super) fn poll_checked(
        &mut self,
        game: HWND,
        check: Option<impl FnOnce(Point, Point) -> bool>,
    ) -> Option<bool> {
        unsafe {
            if GetForegroundWindow() != game {
                return Some(false);
            }
            let now = Instant::now();
            if now < self.due {
                return None;
            }
            match self.step {
                Step::KeyUp(_) | Step::PunchUp(_) => return Some(self.release()),
                Step::NudgeBuy(kind) => {
                    if !ready(game) || WindowFromPoint(self.from) != game {
                        return Some(false);
                    }
                    // A zero delta can be ignored. Move away and back on separate frames.
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::mouse_event(
                        MOUSEEVENTF_MOVE,
                        3,
                        0,
                        0,
                        0,
                    );
                    self.step = Step::ReturnBuy(kind);
                    self.due = now + kind.nudge();
                }
                Step::ReturnBuy(kind) => {
                    if !ready(game) || WindowFromPoint(self.from) != game {
                        return Some(false);
                    }
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::mouse_event(
                        MOUSEEVENTF_MOVE,
                        -3,
                        0,
                        0,
                        0,
                    );
                    self.step = Step::AimBuy {
                        kind,
                        retry: false,
                        refreshed: false,
                    };
                    self.due = now + kind.nudge();
                }
                Step::AimBuy {
                    kind,
                    retry,
                    refreshed,
                } => {
                    let mut pos = POINT::default();
                    if !ready(game)
                        || WindowFromPoint(self.from) != game
                        || GetCursorPos(&mut pos) == 0
                    {
                        return Some(false);
                    }
                    if pos.x != self.from.x || pos.y != self.from.y {
                        if retry || SetCursorPos(self.from.x, self.from.y) == 0 {
                            return Some(false);
                        }
                        self.step = Step::AimBuy {
                            kind,
                            retry: true,
                            refreshed: false,
                        };
                        self.due = now + kind.nudge();
                        return None;
                    }
                    if !refreshed {
                        // Give Roblox a separate relative move after the absolute
                        // position settles, then recheck the pixel before pressing.
                        windows_sys::Win32::UI::Input::KeyboardAndMouse::mouse_event(
                            MOUSEEVENTF_MOVE,
                            0,
                            0,
                            0,
                            0,
                        );
                        self.step = Step::AimBuy {
                            kind,
                            retry,
                            refreshed: true,
                        };
                        self.due = now + kind.settle();
                        return None;
                    }
                    if kind == Buy::Preview {
                        self.step = Step::RestoreCursor;
                        self.due = now + Duration::from_millis(1050);
                    } else {
                        if !send(mouse_event(MOUSEEVENTF_LEFTDOWN)) {
                            return Some(false);
                        }
                        if kind == Buy::Button {
                            // The hand or a moving target can appear next. Leave the
                            // pointer on the row and release without a restore delay.
                            self.step = Step::PunchUp(MOUSEEVENTF_LEFTUP);
                            self.due = now + Duration::from_millis(22);
                        } else {
                            self.step = Step::Release;
                            self.due = now + kind.settle();
                        }
                    }
                }
                Step::Press => {
                    // Revalidate only before down. Drag, release and Drop
                    // must never wait for a HUD read.
                    if let Some(check) = check {
                        let Some(to) = self.to else {
                            return Some(false);
                        };
                        let mut origin = POINT::default();
                        let mut current = POINT::default();
                        if ClientToScreen(game, &mut origin) == 0
                            || !check(
                                (self.from.x - origin.x, self.from.y - origin.y),
                                (to.x - origin.x, to.y - origin.y),
                            )
                            || ClientToScreen(game, &mut current) == 0
                            || (current.x, current.y) != (origin.x, origin.y)
                            || WindowFromPoint(to) != game
                        {
                            return Some(false);
                        }
                    }
                    let mut p = POINT::default();
                    if !ready(game)
                        || GetCursorPos(&mut p) == 0
                        || (p.x - self.from.x).abs() >= 4
                        || (p.y - self.from.y).abs() >= 4
                        || WindowFromPoint(p) != game
                        || !send(mouse_event(MOUSEEVENTF_LEFTDOWN))
                    {
                        return Some(false);
                    }
                    self.step = if self.to.is_some() {
                        Step::Drag(1)
                    } else {
                        Step::Release
                    };
                    self.due = now
                        + Duration::from_millis(if self.to.is_some() { DRAG_GRAB_MS } else { 32 });
                }
                Step::Drag(index) => {
                    let end = self.to.unwrap();
                    let point = POINT {
                        x: self.from.x
                            + (end.x - self.from.x) * i32::from(index) / i32::from(DRAG_STEPS),
                        y: self.from.y
                            + (end.y - self.from.y) * i32::from(index) / i32::from(DRAG_STEPS),
                    };
                    if WindowFromPoint(point) != game || !move_drag(point) {
                        return Some(false);
                    }
                    if index < DRAG_STEPS {
                        self.step = Step::Drag(index + 1);
                        self.due = now + Duration::from_millis(DRAG_STEP_MS);
                    } else {
                        self.step = Step::Release;
                        self.due = now + Duration::from_millis(DRAG_DROP_MS);
                    }
                }
                Step::Release => {
                    if !self.release() {
                        return Some(false);
                    }
                    self.step = Step::RestoreCursor;
                    self.due = now
                        + Duration::from_millis(if self.to.is_some() {
                            DRAG_RESTORE_MS
                        } else {
                            32
                        });
                }
                Step::RestoreCursor => {
                    if GetForegroundWindow() == game {
                        SetCursorPos(self.saved.x, self.saved.y);
                    }
                    return Some(true);
                }
                Step::Done => return Some(true),
            }
        }
        None
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.release();
    }
}

#[test]
fn drag_checks_only_apply_before_press_and_never_to_release() {
    assert!(Step::Press.needs_drag_check(true));
    assert!(!Step::Press.needs_drag_check(false));
    for step in [
        Step::Drag(1),
        Step::Release,
        Step::KeyUp(1),
        Step::PunchUp(1),
        Step::RestoreCursor,
    ] {
        assert!(!step.needs_drag_check(true));
    }
}

#[test]
fn fixed_buttons_use_the_weight_selector_aim_sequence() {
    let aim = |b: Buy| (3 * b.nudge() + b.settle()).as_millis();
    assert_eq!(aim(Buy::Button), 32);
    assert_eq!(aim(Buy::Tool), 200);
    assert_eq!(aim(Buy::Preview), 200);
}
