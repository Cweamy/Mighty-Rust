// A color-keyed owned popup. Transparent pixels pass input through to Roblox.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use windows_sys::{
    Win32::{
        Foundation::{LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture},
    },
    core::w,
};

const KEY: u32 = 0xff00ff;
mod dashboard;
mod disconnect;
pub(crate) mod fatigue;
mod instance;
mod invite;
pub(crate) use instance::{Launch, launch};
mod lift_clock;
mod notifications;
pub(crate) use notifications::snapshot::ocr_pair;
mod replay;
mod signals;
mod stop;
mod updates;
pub(crate) mod window;
use crate::shop::Shop;
use dashboard::Action;
const W: i32 = 704;
const H: i32 = 464;
const BAR: i32 = 270;
const TITLE: i32 = 54;
const SHOW_DASHBOARD: u32 = WM_APP + 3;
const REPLAY: u32 = WM_APP + 1;

struct Overlay {
    game: HWND,
    center: (i32, i32),
    open: bool,
    hover: bool,
    stats: crate::stats::Stats,
    strike: crate::strike::Strike,
    speed: crate::speed::Speed,
    solo: crate::solo::Solo,
    picking: Option<Shop>,
    lift: crate::lift::Lift,
    treadmill: crate::treadmill::Treadmill,
    stop_binding: bool,
    eat: crate::eat::AutoEat,
    combat: crate::combat::Combat,
    page: Option<usize>,
    breakdown: bool,
    expanded_activity: bool,
    config_open: bool,
    scrolling: dashboard::settings::Scroll,
    updates: updates::Session,
    number: dashboard::numbers::Editor,
    replay: replay::Replay,
    signals: signals::Signals,
    prefs: notifications::Preferences,
    food_report: bool,
    dash_display: Option<(u8, u64)>,
    disconnected: bool,
    recorder: crate::recording::Recorder,
    hot: Option<Action>,
    pressed: Option<Action>,
    drag: Option<(POINT, (i32, i32))>,
    moved: bool,
    startup: bool,
    intro_finished: Option<u32>,
    animating: bool,
    transition: std::time::Instant,
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn reveal(seconds: f32) -> (i32, f32) {
    let width = 20 + ((BAR - 20) as f32 * ease((seconds - 0.18) / 0.68)).round() as i32;
    (width, ease((seconds - 0.86) / 0.45))
}

fn clamp_center((x, y): (i32, i32), width: i32, height: i32, open: bool) -> (i32, i32) {
    let r = if open { W / 2 } else { BAR / 2 };
    let bottom = if open { H } else { TITLE };
    (
        x.clamp(r, (width - r).max(r)),
        y.clamp(0, (height - bottom).max(0)),
    )
}

unsafe fn cursor() -> POINT {
    let mut p = POINT::default();
    GetCursorPos(&mut p);
    p
}

impl Overlay {
    fn new(game: HWND, width: i32) -> io::Result<Self> {
        let dir = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
            .join("MightyRust");
        Ok(Self {
            game,
            center: (width / 2, 8),
            open: true,
            hover: false,
            stats: crate::stats::Stats::load()?,
            lift: crate::lift::Lift::load(dir.clone()),
            treadmill: crate::treadmill::Treadmill::load(dir.clone()),
            speed: crate::speed::Speed::load(dir.clone()),
            solo: crate::solo::Solo::load(dir.clone()),
            picking: None,
            strike: crate::strike::Strike::load(dir.clone()),
            stop_binding: false,
            eat: crate::eat::AutoEat::load()?,
            combat: crate::combat::Combat::load(dir.clone()),
            page: None,
            breakdown: false,
            expanded_activity: false,
            config_open: false,
            scrolling: Default::default(),
            updates: Default::default(),
            number: Default::default(),
            replay: replay::Replay::load(&dir),
            signals: Default::default(),
            recorder: crate::recording::Recorder::default(),
            prefs: notifications::Preferences::load(dir),
            food_report: false,
            dash_display: None,
            disconnected: false,
            hot: None,
            pressed: None,
            drag: None,
            moved: false,
            startup: true,
            intro_finished: None,
            animating: true,
            transition: std::time::Instant::now(),
        })
    }
    fn shop_spot(&self, shop: Shop) -> Option<crate::eat::vision::Point> {
        match shop {
            Shop::Speed => self.speed.spot,
            Shop::Solo => self.solo.spot,
        }
    }
    fn shop_message(&mut self, shop: Shop, message: &'static str) {
        match shop {
            Shop::Speed => self.speed.message = message,
            Shop::Solo => self.solo.message = message.into(),
        }
    }
    fn save_spot(&mut self, shop: Shop, p: Option<crate::eat::vision::Point>) {
        match shop {
            Shop::Speed => self.speed.save(p),
            Shop::Solo => self.solo.save(p),
        }
    }
    fn press(&mut self, x: i32, y: i32) -> Option<Action> {
        self.food_report = false;
        let pressed = self.hit(x, y);
        // Cancel on X-down, before any settings commits or worker polling.
        if pressed == Some(Action::Close) {
            self.updates.close_pressed();
        }
        self.number.error.clear();
        if pressed != Some(Action::ReplayBind) {
            self.replay.cancel_binding();
        }
        if pressed != Some(Action::StopBind) {
            self.stop_binding = false;
        }
        if pressed != Some(Action::Bind) {
            self.eat.binding = false;
        }
        // Invalid edits can block Start Auto, but window controls must still work.
        if (self.commit_number()
            && self.strike.commit()
            && self.speed.commit()
            && self.prefs.commit())
            || matches!(
                pressed,
                Some(Action::Minimize | Action::Title | Action::Close | Action::Grip)
            )
        {
            pressed
        } else {
            None
        }
    }
    fn finish_intro(&mut self, tick: u32) {
        self.open = true;
        self.startup = false;
        self.animating = false;
        self.pressed = None;
        self.moved = false;
        self.intro_finished = Some(tick);
    }
    fn consume_intro_click(&mut self, x: i32, y: i32, posted: u32, now: u32) -> bool {
        // Compare Windows message timestamps so a queued click on the final
        // animation frame cannot be interpreted as a dashboard action.
        let elapsed = self
            .intro_finished
            .map(|end| posted.wrapping_sub(end) as i32);
        if self.startup || elapsed.is_some_and(|ms| ms <= 0) {
            self.finish_intro(now);
            return true;
        }
        // Absorb the second tap of a startup double-click on the title only.
        if elapsed.is_some_and(|ms| ms <= 350) && self.open && self.hit(x, y) == Some(Action::Title)
        {
            self.pressed = None;
            return true;
        }
        self.intro_finished = None;
        false
    }
    fn toggle_title(&mut self) {
        self.open = !self.open;
        self.startup = false;
        self.animating = false;
    }
    fn accepts_stop(&self) -> bool {
        !self.open
            && (self.strike.testing()
                || self.speed.running()
                || self.solo.running()
                || self.picking.is_some()
                || self.lift.mode().is_some()
                || self.treadmill.mode().is_some()
                || self.combat.testing()
                || self.combat.evading())
    }
    unsafe fn sync(&mut self, hwnd: HWND) {
        if self.open {
            self.disconnected = false;
        }
        let farming = if let Some(mode) = self.lift.mode().or(self.treadmill.mode()) {
            Some(mode)
        } else if self.solo.farming() {
            Some(crate::solo::MODE)
        } else if self.speed.running() && !self.speed.preview {
            Some(1)
        } else if self.strike.testing() && self.strike.auto && self.strike.test_sets.is_none() {
            Some(0)
        } else {
            None
        };
        self.stats.set_farming(farming);
        let dash = (!self.open
            && (self.combat.evading()
                || self.combat.testing()
                    && matches!(
                        self.combat.test,
                        crate::combat::Test::Movement | crate::combat::Test::RunList
                    )))
        .then(|| self.combat.dash_status());
        if self.dash_display != dash {
            self.dash_display = dash;
            InvalidateRect(hwnd, null_mut(), 0);
        }
        if self.stats.tick() && (self.open || self.combat.testing() || !self.eat.status.is_empty())
        {
            InvalidateRect(hwnd, null_mut(), 0);
        }
        if IsWindow(self.game) == 0 {
            DestroyWindow(hwnd);
            return;
        }
        if IsIconic(self.game) != 0 || IsWindowVisible(self.game) == 0 {
            if IsWindowVisible(hwnd) != 0 {
                ShowWindow(hwnd, SW_HIDE);
            }
            return;
        }
        let mut bounds = RECT::default();
        let mut origin = POINT::default();
        if GetClientRect(self.game, &mut bounds) == 0 || ClientToScreen(self.game, &mut origin) == 0
        {
            return;
        }
        let (width, height) = (bounds.right, bounds.bottom);
        let p = cursor();
        if let Some((start, base)) = self.drag {
            let (dx, dy) = (p.x - start.x, p.y - start.y);
            self.moved |= dx.abs().max(dy.abs()) >= 8;
            if self.moved {
                self.center = (base.0 + dx, base.1 + dy);
            }
        }
        self.center = clamp_center(self.center, width, height, self.open);
        let (cx, cy) = self.center;
        let (left, top) = (origin.x + cx - W / 2, origin.y + cy);
        let mut old = RECT::default();
        GetWindowRect(hwnd, &mut old);
        if old.left != left || old.top != top || IsWindowVisible(hwnd) == 0 {
            SetWindowPos(
                hwnd,
                null_mut(),
                left,
                top,
                W,
                H,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        let (x, y) = (p.x - left, p.y - top);
        let over = (0..W).contains(&x) && (0..H).contains(&y) && WindowFromPoint(p) == hwnd;
        self.update_hover(hwnd, over, x, y);
    }

    unsafe fn update_hover(&mut self, hwnd: HWND, over: bool, x: i32, y: i32) {
        let hover = over && (0..TITLE).contains(&y) && (0..W).contains(&x);
        let hot = if over && !self.animating {
            self.hit(x, y)
        } else {
            None
        };
        if hover != self.hover || hot != self.hot || self.animating {
            self.hot = hot;
            if self.animating && self.transition.elapsed().as_secs_f32() >= 1.80 {
                self.finish_intro(
                    windows_sys::Win32::System::SystemInformation::GetTickCount64() as u32,
                );
            }
            self.hover = hover;
            InvalidateRect(hwnd, null_mut(), 0);
        }
    }

    unsafe fn paint(&self, dc: HDC) {
        fill(dc, 0, 0, W, H, KEY);
        let elapsed = self.transition.elapsed().as_secs_f32();
        let factor = if self.startup {
            ease((elapsed - 1.48) / 0.32)
        } else {
            0.
        };
        if self.open && (!self.startup || factor >= 1.) {
            self.dashboard(dc);
            return;
        }
        let (base, opacity) = if self.startup {
            reveal(elapsed)
        } else {
            (BAR, 1.)
        };
        let width = base + ((W - base) as f32 * factor) as i32;
        let height = TITLE + ((H - TITLE) as f32 * factor) as i32;
        let x = (W - width) / 2;
        let white = if self.hover { 0xffffff } else { 0xd6d6d6 };
        fill(dc, x + 5, 5, width - 10, height - 10, 0x414141);
        fill(dc, x + 6, 6, width - 12, height - 12, 0x101010);
        corners(dc, x, 0, width, height, 9, white);
        if height > TITLE + 6 {
            fill(dc, x + 12, TITLE - 4, width - 24, 1, 0x343434);
        }
        if !self.open && !self.animating {
            self.grip(dc, x + width);
            if self.disconnected {
                label(dc, W / 2, 18, "Roblox disconnected", 16, 0x8080ff);
                label(dc, W / 2, 36, "Macro stopped", 12, white);
                return;
            }
            if self.recorder.enabled() {
                fill(dc, x + 16, 23, 7, 7, 0x575fff);
            }
            if self.combat.evading() {
                let title = self.combat.alert().unwrap_or_else(|| "Evading".into());
                let phase = self.combat.movement().map_or("Run", |(_, _, phase)| phase);
                centered_label(
                    dc,
                    W / 2,
                    18,
                    234,
                    &format!("{title}  /  {phase}"),
                    14,
                    0x8080ff,
                );
                centered_label(dc, W / 2, 36, 234, &self.combat.dash_label(), 12, white);
                return;
            }
            if self.lift.mode().is_some() || self.treadmill.mode().is_some() {
                let (title, line) = if self.lift.eating || self.treadmill.eating {
                    ("Auto Eat".to_string(), self.eat.status.clone())
                } else if self.treadmill.mode().is_some() {
                    self.treadmill.labels()
                } else {
                    (self.lift.label(), self.lift.progress())
                };
                centered_label(dc, W / 2, 18, 248, &title, 15, white);
                centered_label(dc, W / 2, 36, 248, &line, 12, 0x6260ff);
                return;
            }
            if self.solo.running() {
                let (title, line) = if self.solo.eating {
                    ("Auto Eat".into(), self.eat.status.clone())
                } else {
                    self.solo.labels()
                };
                centered_label(dc, W / 2, 18, 248, &title, 15, white);
                centered_label(dc, W / 2, 36, 248, &line, 12, 0x6260ff);
                return;
            }
            if self.picking.is_some() || self.speed.running() {
                let progress;
                centered_label(
                    dc,
                    W / 2,
                    18,
                    248,
                    if self.picking.is_some() {
                        "Click the buy spot"
                    } else if !self.speed.preview
                        && let Some(n) = self.speed.progress().remaining()
                    {
                        progress =
                            format!("{} · {} left · {}", self.speed.message, n, self.speed.eta());
                        &progress
                    } else {
                        self.speed.message
                    },
                    15,
                    white,
                );
                let line = if self.picking.is_some() {
                    "Esc to cancel".into()
                } else if self.speed.preview {
                    "Preview only · No click".into()
                } else if self.speed.eating {
                    self.eat.status.clone()
                } else {
                    self.speed.count_label().to_string()
                };
                centered_label(dc, W / 2, 36, 248, &line, 12, 0x6260ff);
                return;
            }
            if self.strike.testing() && self.eat.busy() && self.strike.auto {
                label(dc, W / 2, 18, "Auto Eat", 16, white);
                label(dc, W / 2, 36, &self.eat.status, 12, 0x6260ff);
                return;
            }
            if self.strike.testing() {
                label(dc, W / 2, 18, &self.strike.status(), 16, white);
                label(
                    dc,
                    W / 2,
                    36,
                    &if let Some(note) = self.strike.scalar_note() {
                        format!("Scalar · {note}")
                    } else if let Some(done) = self.strike.test_sets {
                        format!("Fatigue test   {done}/7 sets")
                    } else if self.strike.auto && !self.strike.tracking() {
                        "Continuous".into()
                    } else if self.strike.auto {
                        format!(
                            "{} sets   /   {}",
                            self.strike.count(),
                            self.strike.estimate()
                        )
                    } else {
                        format!(
                            "{}   /   {} to stop",
                            self.strike.audio_status(),
                            self.eat.config.stop_name()
                        )
                    },
                    12,
                    0x6260ff,
                );
                return;
            }
            if self.combat.testing() && self.combat.test == crate::combat::Test::Turn {
                label(dc, W / 2, 26, "Testing turn", 16, white);
                return;
            }
            if self.combat.testing() {
                let title = self.combat.movement().map_or_else(
                    || "Movement test".to_string(),
                    |(n, dir, phase)| format!("#{n}  {dir}  /  {phase}"),
                );
                let title = match self.combat.test {
                    crate::combat::Test::List | crate::combat::Test::RunList => {
                        self.combat.roster.status.clone()
                    }
                    _ => title,
                };
                label(dc, W / 2, 18, &title, 15, white);
                let detail = if matches!(
                    self.combat.test,
                    crate::combat::Test::Movement | crate::combat::Test::RunList
                ) {
                    format!(
                        "{}s  /  {}",
                        self.combat.seconds(),
                        self.combat.dash_label()
                    )
                } else {
                    format!(
                        "{} s   /   {} to stop",
                        self.combat.seconds(),
                        self.eat.config.stop_name()
                    )
                };
                centered_label(dc, W / 2, 36, 234, &detail, 12, 0x6260ff);
                return;
            }
            if let Some(alert) = self.combat.alert() {
                label(dc, W / 2, 18, &alert, 16, 0x8080ff);
                let detail = self.combat.movement().map_or_else(
                    || "In combat".to_string(),
                    |(n, dir, phase)| format!("#{n} {dir} / {phase}"),
                );
                label(
                    dc,
                    W / 2,
                    36,
                    if self.combat.roster.enabled && !self.combat.roster.status.is_empty() {
                        &self.combat.roster.status
                    } else {
                        &detail
                    },
                    12,
                    white,
                );
                return;
            }
            if !self.eat.status.is_empty()
                && self
                    .stats
                    .active
                    .is_some_and(|i| self.eat.config.enabled[i])
            {
                label(dc, W / 2, 18, APP_NAME, 16, white);
                label(dc, W / 2, 36, &self.eat.status, 11, 0x6260ff);
                return;
            }
        }
        if opacity > 0. {
            let shade = 16 + (((white & 255) - 16) as f32 * opacity) as u32;
            label(dc, W / 2, TITLE / 2, APP_NAME, 18, shade * 0x010101);
        }
    }
}

unsafe fn fill(dc: HDC, x: i32, y: i32, w: i32, h: i32, color: u32) {
    SetDCBrushColor(dc, color);
    FillRect(
        dc,
        &RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        },
        GetStockObject(DC_BRUSH),
    );
}
unsafe fn corners(dc: HDC, x: i32, y: i32, w: i32, h: i32, n: i32, c: u32) {
    for a in [0, 1] {
        for b in [0, 1] {
            fill(dc, x + a * (w - n), y + b * (h - 2), n, 2, c);
            fill(dc, x + a * (w - 2), y + b * (h - n), 2, n, c);
        }
    }
}
// GDI fonts are shared across paints on the UI thread. Each drawing helper
// restores the previous selection before the thread's cache is destroyed.
#[derive(Default)]
struct Fonts(std::collections::HashMap<(i32, i32, bool), HFONT>);
impl Drop for Fonts {
    fn drop(&mut self) {
        for font in self.0.values() {
            unsafe {
                DeleteObject(*font);
            }
        }
    }
}
fn ui_font(size: i32, weight: i32, mono: bool) -> HFONT {
    thread_local! {static FONTS:std::cell::RefCell<Fonts>=Default::default();}
    FONTS.with(|cache| {
        *cache
            .borrow_mut()
            .0
            .entry((size, weight, mono))
            .or_insert_with(|| unsafe {
                CreateFontW(
                    -size,
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    1,
                    0,
                    0,
                    4,
                    0,
                    if mono { w!("Consolas") } else { w!("Segoe UI") },
                )
            })
    })
}
unsafe fn label(dc: HDC, x: i32, y: i32, text: &str, size: i32, color: u32) {
    centered_label(dc, x, y, 208, text, size, color);
}
unsafe fn centered_label(dc: HDC, x: i32, y: i32, width: i32, text: &str, size: i32, color: u32) {
    if text.is_empty() {
        return;
    }
    let font = ui_font(size, 600, false);
    let old = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, color);
    let text: Vec<_> = text.encode_utf16().collect();
    let mut r = RECT {
        left: x - width / 2,
        right: x + width / 2,
        top: y - 19,
        bottom: y + 19,
    };
    DrawTextW(
        dc,
        text.as_ptr(),
        text.len() as i32,
        &mut r,
        DT_SINGLELINE | DT_CENTER | DT_VCENTER,
    );
    SelectObject(dc, old);
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == instance::RELAUNCH {
        return instance::reply(hwnd, wp);
    }
    // Taskbar and Alt+Tab activation must not consume a direct overlay click.
    if msg == WM_ACTIVATE && wp as u16 == WA_ACTIVE as u16 {
        PostMessageW(hwnd, SHOW_DASHBOARD, 0, 0);
    }
    if msg == WM_MOUSEACTIVATE {
        // Activate and deliver the original click, even when Roblox has focus.
        return MA_ACTIVATE as LRESULT;
    }
    if msg == WM_SETCURSOR {
        SetCursor(LoadCursorW(null_mut(), IDC_CROSS));
        return 1;
    }
    if msg == WM_DESTROY {
        PostQuitMessage(0);
        return 0;
    }
    if msg == WM_ERASEBKGND {
        return 1;
    }
    if msg == WM_PAINT {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let buffer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as HDC;
        if !buffer.is_null() {
            BitBlt(dc, 0, 0, W, H, buffer, 0, 0, SRCCOPY);
        }
        EndPaint(hwnd, &ps);
        return 0;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

unsafe fn place_picker(picker: HWND, game: HWND) -> bool {
    let mut origin = POINT::default();
    !picker.is_null()
        && IsIconic(game) == 0
        && dimensions(game).is_ok_and(|d| d.0 == FALLBACK)
        && ClientToScreen(game, &mut origin) != 0
        && SetWindowPos(
            picker,
            HWND_TOP,
            origin.x,
            origin.y,
            800,
            599,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        ) != 0
}

pub fn run(game: HWND) -> io::Result<()> {
    unsafe {
        if launch() != Launch::Start {
            return Ok(());
        }
        let instance = GetModuleHandleW(null_mut());
        let hwnd = window::create(game)?;
        // A faint, owned layer intercepts the setup click even without foreground focus.
        let picker_class = w!("MightyRustSpeedPicker");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: instance,
            lpszClassName: picker_class,
            hCursor: LoadCursorW(null_mut(), IDC_CROSS),
            hbrBackground: GetStockObject(BLACK_BRUSH) as HBRUSH,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let picker = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            picker_class,
            null_mut(),
            WS_POPUP,
            0,
            0,
            800,
            599,
            hwnd,
            null_mut(),
            instance,
            null_mut(),
        );
        if !picker.is_null() && SetLayeredWindowAttributes(picker, 0, 18, LWA_ALPHA) == 0 {
            DestroyWindow(picker);
        }
        // Keep the entire surface invisible until Windows has painted frame one.
        if SetLayeredWindowAttributes(hwnd, KEY, 0, LWA_COLORKEY | LWA_ALPHA) == 0
            || SetTimer(hwnd, 1, 16, None) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let screen = GetDC(null_mut());
        let buffer = CreateCompatibleDC(screen);
        // Keep antialiased pixel drawing in system memory.
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = W;
        info.bmiHeader.biHeight = -H;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut pixels = null_mut();
        let bitmap = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
        ReleaseDC(null_mut(), screen);
        if bitmap.is_null() {
            DeleteDC(buffer);
            DestroyWindow(hwnd);
            return Err(io::Error::last_os_error());
        }
        let previous = SelectObject(buffer, bitmap);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, buffer as isize);
        let mut ui = Overlay::new(game, dimensions(game)?.0.0)?;
        ui.paint(buffer);
        ui.sync(hwnd);
        InvalidateRect(hwnd, null_mut(), 0);
        UpdateWindow(hwnd);
        GdiFlush();
        if SetLayeredWindowAttributes(hwnd, KEY, 255, LWA_COLORKEY | LWA_ALPHA) == 0 {
            return Err(io::Error::last_os_error());
        }
        ui.transition = std::time::Instant::now();
        ui.updates = updates::Session::live();
        let mut restart = None;
        let mut right_pressed = false;
        let mut msg = MSG::default();
        let mut lifting_clock = lift_clock::LiftClock::default();
        let mut invite = invite::Invite::default();
        let mut connection = disconnect::Monitor::default();
        let mut stop_keys = stop::StopKeys::default();
        while instance::wait(&ui, || {
            lifting_clock.next(
                hwnd,
                &mut msg,
                ui.lift.interval_ms().or(ui.treadmill.interval_ms()),
            )
        }) {
            let mut manual_stop = false;
            if msg.message == WM_INPUT {
                manual_stop = ui.accepts_stop()
                    && stop_keys.pressed(msg.lParam, game, ui.replay.key, ui.eat.config.stop_key);
                DispatchMessageW(&msg);
                if !manual_stop {
                    continue;
                }
                // Process cancellation before any further farming input.
                msg.message = WM_TIMER;
            }
            if msg.message == WM_TIMER && ui.accepts_stop() {
                manual_stop |=
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(27) < 0;
            }
            if msg.message == WM_TIMER && connection.detected(&ui) {
                invite = Default::default();
                ui.stop_disconnected();
                crate::eat::windows::release_held_keys();
                ui.sync(hwnd);
                InvalidateRect(hwnd, null_mut(), 0);
            }
            if manual_stop {
                crate::eat::windows::release_held_keys();
            }
            if msg.message == WM_TIMER
                && ui
                    .updates
                    .poll(right_pressed || ui.pressed == Some(Action::Close))
            {
                InvalidateRect(hwnd, null_mut(), 0);
            }
            if msg.message == WM_TIMER && ui.prefs.poll(game, ui.stats.active.is_some()) {
                InvalidateRect(hwnd, null_mut(), 0);
            }
            if msg.message == WM_TIMER
                && invite.tick(
                    game,
                    !manual_stop
                        && !ui.open
                        && !ui.eat.busy()
                        && !ui.combat.evading()
                        && (ui.stats.active.is_some() || (ui.strike.testing() && ui.strike.auto)),
                )
            {
                continue;
            }
            match msg.message {
                SHOW_DASHBOARD
                    if !ui.open && ui.picking.is_none() && GetForegroundWindow() == hwnd =>
                {
                    ui.open = true;
                    ui.startup = false;
                    ui.animating = false;
                    ui.sync(hwnd);
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                // Input could have started after the replay was queued.
                REPLAY if !ui.idle_for_relaunch() => continue,
                REPLAY => {
                    SetLayeredWindowAttributes(hwnd, KEY, 0, LWA_COLORKEY | LWA_ALPHA);
                    ui.open = true;
                    ui.page = None;
                    ui.config_open = false;
                    ui.intro_finished = None;
                    ui.startup = true;
                    ui.animating = true;
                    ui.transition = std::time::Instant::now();
                    ui.paint(buffer);
                    ui.sync(hwnd);
                    UpdateWindow(hwnd);
                    GdiFlush();
                    SetLayeredWindowAttributes(hwnd, KEY, 255, LWA_COLORKEY | LWA_ALPHA);
                }
                WM_KEYDOWN | WM_SYSKEYDOWN if ui.replay.binding => {
                    if msg.lParam & (1 << 30) == 0 {
                        ui.replay.bind(msg.wParam as u16);
                    }
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                WM_KEYDOWN if matches!(ui.pressed, Some(Action::FoodTrack(..))) => {
                    if msg.wParam == 27 {
                        ui.pressed = None;
                        ui.number = Default::default();
                        ReleaseCapture();
                        InvalidateRect(hwnd, null_mut(), 0);
                    }
                }
                WM_KEYDOWN if ui.number.active() => {
                    ui.number_key(msg.wParam as u16);
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                WM_KEYDOWN if ui.prefs.editing.is_some() => {
                    ui.prefs.key(msg.wParam as u16);
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                WM_KEYDOWN if ui.speed.edit.is_some() => {
                    ui.speed.key(msg.wParam as u16);
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                WM_KEYDOWN if ui.strike.edit.is_some() => {
                    ui.strike.key(msg.wParam as u16);
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                WM_KEYDOWN if ui.stop_binding => {
                    let k = msg.wParam as u16;
                    if k == 27 {
                        ui.stop_binding = false;
                    } else if k == 8 || crate::eat::Config::can_stop(k) {
                        ui.eat.config.stop_key = (k != 8).then_some(k);
                        ui.stop_binding = false;
                        ui.eat.save();
                    }
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                WM_KEYDOWN if ui.eat.binding => {
                    ui.eat.bind(msg.wParam as u16);
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                WM_KEYDOWN
                    if ui.open
                        && ui.config_open
                        && !ui.animating
                        && ui.pressed.is_none()
                        && ui.scrolling.keyboard(msg.wParam as u16) =>
                {
                    ui.sync(hwnd);
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                WM_MOUSEWHEEL
                    if ui.open && ui.config_open && !ui.animating && ui.pressed.is_none() =>
                {
                    let (x, y) = click_point(msg.lParam);
                    let mut pos = POINT { x, y };
                    if ScreenToClient(hwnd, &mut pos) != 0
                        && (0..W).contains(&pos.x)
                        && (TITLE..H).contains(&pos.y)
                    {
                        ui.commit_number();
                        ui.prefs.commit();
                        ui.stop_binding = false;
                        ui.eat.binding = false;
                        ui.replay.cancel_binding();
                        ui.scrolling.wheel((msg.wParam >> 16) as i16 as i32);
                        ui.sync(hwnd);
                        InvalidateRect(hwnd, null_mut(), 0);
                    }
                }
                WM_TIMER if ui.lift.mode().is_some() || ui.treadmill.mode().is_some() => {
                    let before = (ui.lift.display_state(), ui.treadmill.display_state());
                    ui.recorder.poll();
                    let cancel = ui.open || manual_stop;
                    let lost = GetForegroundWindow() != game;
                    if ui.treadmill.mode().is_some() {
                        if cancel {
                            ui.treadmill.stop("Stopped");
                        } else if lost {
                            if !ui.treadmill.starting() {
                                ui.treadmill.stop("Roblox lost focus");
                            }
                        } else {
                            ui.treadmill
                                .tick(game, &mut ui.eat, &mut ui.stats, &mut ui.combat);
                        }
                    } else if cancel {
                        ui.lift.stop("Stopped");
                    } else if lost {
                        if !ui.lift.starting() {
                            ui.lift.stop("Roblox lost focus");
                        }
                    } else if ui.lift.release_for_tick() {
                        ui.lift
                            .tick(game, &mut ui.eat, &mut ui.stats, &mut ui.combat);
                    }
                    if ui.lift.mode().is_none() && ui.treadmill.mode().is_none() {
                        ui.eat.interrupt();
                        if !ui.combat.evading() {
                            ui.open = true;
                        }
                    }
                    ui.sync(hwnd);
                    if ui.lift.eating
                        || ui.treadmill.eating
                        || before != (ui.lift.display_state(), ui.treadmill.display_state())
                    {
                        InvalidateRect(hwnd, null_mut(), 0);
                    }
                }
                WM_TIMER if ui.solo.running() => {
                    // Deliberately separate from combat, including healing, eating
                    // and shutdown. Durability damage must not trigger evasion.

                    let before = ui.solo.display_state();
                    ui.recorder.poll();
                    let focused = GetForegroundWindow() == game;
                    if manual_stop || ui.open || (!focused && !ui.solo.starting()) {
                        let stop_tool = manual_stop
                            && !ui.open
                            && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(
                                27,
                            ) >= 0;
                        ui.solo.cancel(game, focused, stop_tool);
                    } else if focused {
                        ui.solo.tick(game, &mut ui.eat, &mut ui.stats);
                    }
                    if !ui.solo.running() {
                        ui.eat.interrupt();
                        ui.open = true;
                    }
                    ui.sync(hwnd);
                    if ui.solo.eating || before != ui.solo.display_state() {
                        InvalidateRect(hwnd, null_mut(), 0);
                    }
                }
                WM_TIMER if ui.picking.is_some() || ui.speed.running() => {
                    let cancel = manual_stop;
                    if let Some(shop) = ui.picking {
                        if cancel || !place_picker(picker, game) {
                            ui.picking = None;
                            ShowWindow(picker, SW_HIDE);
                            ui.shop_message(shop, "Selection cancelled");
                        }
                    } else {
                        ui.recorder.poll();
                        let interrupt = cancel || GetForegroundWindow() != game || ui.open;
                        if !cancel
                            && !ui.open
                            && GetForegroundWindow() != game
                            && ui.speed.starting()
                        {
                            continue;
                        }
                        let busy =
                            !ui.speed.preview && ui.combat.tick(game, !interrupt, !interrupt);
                        if interrupt || busy {
                            ui.eat.interrupt();
                            ui.speed.stop(if busy {
                                "Combat interrupted training"
                            } else if !cancel && !ui.open {
                                "Roblox lost focus. Click the game and retry."
                            } else {
                                "Stopped"
                            });
                        } else {
                            if !ui.speed.preview && ui.speed.can_eat() {
                                ui.eat.tick(game, &mut ui.stats, Some(1));
                            }
                            if let Some(reason) = ui.eat.stop_reason() {
                                ui.speed.stop(reason);
                            } else if ui.eat.busy() {
                                ui.speed.eating = true;
                            } else {
                                ui.speed.tick(game);
                            }
                        }
                    }
                    if ui.picking.is_none() && !ui.speed.running() && ui.combat.movement().is_none()
                    {
                        ui.open = true;
                    }
                    ui.sync(hwnd);
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                WM_LBUTTONDOWN if ui.picking.is_some() => {}
                WM_LBUTTONUP if ui.picking.is_some() => {
                    let shop = ui.picking.take().unwrap();
                    let (x, y) = click_point(msg.lParam);
                    let mut p = POINT { x, y };
                    if msg.hwnd == picker
                        && ClientToScreen(picker, &mut p) != 0
                        && ScreenToClient(game, &mut p) != 0
                        && crate::shop::valid((p.x, p.y))
                        && dimensions(game).is_ok_and(|d| d.0 == FALLBACK)
                    {
                        ui.save_spot(shop, Some((p.x, p.y)));
                    } else {
                        ui.shop_message(shop, "Select a point inside the 800 × 599 game.");
                    }
                    ShowWindow(picker, SW_HIDE);
                    ui.open = true;
                    ui.sync(hwnd);
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                WM_RBUTTONDOWN | WM_RBUTTONUP if ui.picking.is_some() => {}
                WM_TIMER => {
                    if ui.speed.edit.is_some() && GetForegroundWindow() != hwnd {
                        ui.speed.commit();
                        InvalidateRect(hwnd, null_mut(), 0);
                    }
                    ui.recorder.poll();
                    let punching = ui.strike.testing();
                    let testing = ui.combat.testing();
                    if testing && manual_stop {
                        ui.combat.end_test("Stopped by input");
                    }
                    if manual_stop && ui.combat.evading() {
                        ui.combat.suspend();
                        ui.open = true;
                        InvalidateRect(hwnd, null_mut(), 0);
                    }
                    let previous = (ui.combat.alert(), ui.combat.movement());
                    let escaping = ui.combat.evading()
                        && !ui.open
                        && GetForegroundWindow() == game
                        && !manual_stop;
                    let busy = ui.combat.tick(
                        game,
                        !manual_stop && ((punching && ui.strike.auto) || escaping),
                        !ui.open && !ui.animating,
                    );
                    if busy {
                        ui.eat.interrupt();
                    }
                    if testing && !ui.combat.testing() {
                        ui.open = true;
                        ui.startup = false;
                        ui.animating = false;
                        ui.config_open = true;
                        InvalidateRect(hwnd, null_mut(), 0);
                    }
                    if previous != (ui.combat.alert(), ui.combat.movement())
                        || (testing && ui.combat.movement().is_none())
                    {
                        InvalidateRect(hwnd, null_mut(), 0);
                    }
                    if punching {
                        let cancel = ui.open || manual_stop || GetForegroundWindow() != game;
                        let before = ui.strike.status();
                        let audio_before = ui.strike.audio_status().to_owned();
                        let auto = ui.strike.auto;
                        if busy || cancel {
                            ui.eat.interrupt();
                            ui.strike.stop(if busy {
                                "Combat interrupted Auto"
                            } else {
                                "Stopped"
                            });
                        } else {
                            if auto && ui.strike.free_mouse() {
                                ui.eat.tick_training(
                                    game,
                                    &mut ui.stats,
                                    0,
                                    ui.strike.uses_scalar(),
                                );
                            }
                            if auto && let Some(reason) = ui.eat.stop_reason() {
                                ui.strike.stop(reason);
                            } else if auto && ui.eat.busy() {
                                ui.strike.wait_for_food();
                            } else {
                                ui.strike.tick(game, false);
                            }
                        }
                        if !ui.strike.testing() && !busy {
                            ui.open = true;
                            ui.startup = false;
                            ui.animating = false;
                            ui.page = Some(0);
                            ui.config_open = false;
                        }
                        if before != ui.strike.status()
                            || audio_before != ui.strike.audio_status()
                            || !ui.strike.testing()
                        {
                            InvalidateRect(hwnd, null_mut(), 0);
                        }
                    }
                    if !busy && !punching {
                        ui.eat.tick(game, &mut ui.stats, None);
                    }
                    ui.sync(hwnd);
                    // Recover from a lost button-up during a drag.
                    if (ui.drag.is_some()
                        || ui.scrolling.dragging()
                        || matches!(ui.pressed, Some(Action::FoodTrack(..))))
                        && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(1) >= 0
                    {
                        ui.drag = None;
                        ui.scrolling.release();
                        if matches!(ui.pressed, Some(Action::FoodTrack(..))) {
                            ui.number = Default::default();
                            InvalidateRect(hwnd, null_mut(), 0);
                        }
                        ui.pressed = None;
                        ui.moved = false;
                        ReleaseCapture();
                    }
                }
                WM_RBUTTONDOWN => {
                    ui.updates.close_pressed();
                    right_pressed = true;
                }
                WM_CLOSE => {
                    ui.updates.close_pressed();
                    DispatchMessageW(&msg);
                    continue;
                }
                WM_MOUSEMOVE if matches!(ui.pressed, Some(Action::FoodTrack(..))) => {
                    if let Some(Action::FoodTrack(high, end)) = ui.pressed {
                        ui.slide_food(high, end, click_point(msg.lParam).0);
                        ui.sync(hwnd);
                        InvalidateRect(hwnd, null_mut(), 0);
                    }
                }
                WM_MOUSEMOVE if ui.scrolling.dragging() => {
                    ui.scrolling.drag(click_point(msg.lParam).1);
                    ui.sync(hwnd);
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                WM_MOUSEMOVE if msg.wParam & 2 == 0 => {
                    right_pressed = false;
                    if ui.drag.is_some() {
                        ui.sync(hwnd);
                    } else if msg.hwnd == hwnd {
                        // Mouse messages already contain client coordinates. Leave
                        // window positioning and stats writes to the timer.
                        let (x, y) = click_point(msg.lParam);
                        ui.update_hover(hwnd, true, x, y);
                    }
                }
                WM_RBUTTONUP if right_pressed => {
                    DestroyWindow(hwnd);
                    break;
                }
                WM_LBUTTONDOWN => {
                    ui.eat.interrupt();
                    let (x, y) = click_point(msg.lParam);
                    // A click can finish the intro, but never trigger a hidden action.
                    let now =
                        windows_sys::Win32::System::SystemInformation::GetTickCount64() as u32;
                    if ui.consume_intro_click(x, y, msg.time, now) {
                        ui.sync(hwnd);
                        InvalidateRect(hwnd, null_mut(), 0);
                    } else {
                        ui.pressed = ui.press(x, y);
                        ui.moved = false;
                        // Navigate on press. Keep settings and game inputs on release.
                        match ui.pressed {
                            Some(Action::Title) if !ui.open => {
                                ui.toggle_title();
                                ui.pressed = None;
                            }
                            Some(Action::ExpandActivity) => {
                                ui.expanded_activity = !ui.expanded_activity;
                                ui.pressed = None;
                            }
                            Some(Action::DashboardTab(breakdown)) => {
                                ui.breakdown = breakdown;
                                ui.pressed = None;
                            }
                            Some(Action::Day(_) | Action::Segment(_)) => ui.pressed = None,
                            Some(Action::TreadmillPage | Action::TreadmillStat(_)) => {
                                if let Some(Action::TreadmillStat(mode)) = ui.pressed {
                                    ui.treadmill.select_stat(mode);
                                }
                                ui.page = Some(ui.treadmill.selected_stat());
                                ui.config_open = false;
                                ui.pressed = None;
                            }
                            Some(Action::Page(p)) => {
                                ui.page = p;
                                ui.config_open = false;
                                ui.pressed = None;
                            }
                            Some(Action::Jump(i)) => {
                                ui.scrolling.jump(i);
                                ui.pressed = None;
                            }
                            Some(Action::FoodTrack(high, end)) => {
                                ui.slide_food(high, end, x);
                                SetCapture(hwnd);
                            }
                            Some(Action::Scrollbar) => {
                                ui.scrolling.start(y);
                                if ui.scrolling.dragging() {
                                    SetCapture(hwnd);
                                } else {
                                    ui.pressed = None;
                                }
                            }
                            Some(Action::Config) => {
                                ui.page = None;
                                ui.config_open = true;
                                ui.pressed = None;
                            }
                            Some(Action::Strike(crate::strike::Control::Tab(i))) => {
                                ui.strike.act(crate::strike::Control::Tab(i));
                                ui.pressed = None;
                            }
                            Some(action) => {
                                if action == Action::Grip {
                                    ui.drag = Some((cursor(), ui.center));
                                }
                                SetCapture(hwnd);
                            }
                            None => {}
                        }
                        ui.sync(hwnd);
                        InvalidateRect(hwnd, null_mut(), 0);
                    }
                }
                WM_MOUSEMOVE => ui.sync(hwnd),
                WM_LBUTTONUP if matches!(ui.pressed, Some(Action::FoodTrack(..))) => {
                    if let Some(Action::FoodTrack(high, end)) = ui.pressed.take() {
                        ui.slide_food(high, end, click_point(msg.lParam).0);
                        ui.commit_number();
                        ReleaseCapture();
                        ui.sync(hwnd);
                        InvalidateRect(hwnd, null_mut(), 0);
                    }
                }
                WM_LBUTTONUP if ui.pressed.is_none() => {}
                WM_LBUTTONUP => {
                    if ui.drag.is_some() {
                        ui.sync(hwnd);
                    }
                    ui.drag = None;
                    ui.scrolling.release();
                    ReleaseCapture();
                    let (x, y) = click_point(msg.lParam);
                    if ui.pressed.is_some() && !ui.moved && ui.pressed == ui.hit(x, y) {
                        match ui.pressed {
                            Some(Action::Update(updates::Command::Install)) => {
                                ui.pressed = None;
                                if ui.idle_for_relaunch() {
                                    restart = ui.updates.install();
                                    if restart.is_some() {
                                        break;
                                    }
                                }
                            }
                            Some(Action::Update(cmd)) => ui.updates.act(cmd),
                            Some(Action::ShowUpdates) => ui.scrolling.updates(),
                            Some(Action::Close) => {
                                DestroyWindow(hwnd);
                                break;
                            }
                            Some(Action::Strike(control)) => {
                                ui.strike.act(control);
                                if ui.strike.testing() {
                                    ui.eat.tick(game, &mut ui.stats, None);
                                    ui.open = false;
                                    ui.startup = false;
                                    ui.animating = false;

                                    SetForegroundWindow(game);
                                }
                            }
                            Some(Action::Number(field)) => {
                                ui.number.start(field);
                                SetForegroundWindow(hwnd);
                            }
                            Some(Action::ResetDelays) => ui.speed.reset_delays(),
                            Some(Action::Power(change)) => {
                                let c = &mut ui.combat;
                                c.cfg.power = if change == 0 {
                                    1500
                                } else {
                                    (c.cfg.power + change).clamp(100, 4000)
                                };
                                c.result.clear();
                                c.save();
                            }
                            Some(Action::CombatTest(mode)) => {
                                ui.combat.start_test(mode);
                                ui.open = false;
                                ui.startup = false;
                                ui.animating = false;

                                SetForegroundWindow(game);
                            }
                            Some(Action::PlayerListVideo) => {
                                let r = &mut ui.combat.roster;
                                r.enabled = !r.enabled;
                                r.status.clear();
                                ui.combat.save();
                            }
                            Some(Action::EscapeToggle) => {
                                ui.combat.cfg.escape = !ui.combat.cfg.escape;
                                ui.combat.save();
                            }
                            Some(Action::LogMode(mode)) => {
                                ui.combat.cfg.log = mode;
                                ui.combat.save();
                            }
                            Some(Action::CombatHp(log, step)) => {
                                ui.combat.cfg.change(log, step);
                                ui.combat.save();
                            }
                            Some(Action::Record) => ui.recorder.toggle(game),
                            Some(Action::SaveClip) => ui.recorder.save(),
                            Some(Action::ReplayBind) => {
                                if ui.replay.binding {
                                    ui.replay.cancel_binding();
                                } else {
                                    ui.replay.binding = true;
                                }
                                ui.replay.message = "";
                                SetForegroundWindow(hwnd);
                            }
                            Some(Action::ReplayClear) => ui.replay.clear(),
                            Some(Action::ReplayTrigger(trigger)) => {
                                ui.replay.choose(trigger);
                                if ui.replay.binding {
                                    SetForegroundWindow(hwnd);
                                }
                            }
                            Some(Action::NotifyToggle) => ui.prefs.toggle_alerts(),
                            Some(Action::ResetInterval) => ui.prefs.reset_interval(),
                            Some(Action::MonitorToggle) => ui.prefs.toggle_monitor(),
                            Some(Action::MonitorInterval) => {
                                ui.prefs.editing = Some(String::new());
                                SetForegroundWindow(hwnd);
                            }
                            Some(Action::MonitorNow(preview)) => ui.prefs.launch(game, preview),
                            Some(Action::Paste) => ui.prefs.paste(hwnd),
                            Some(Action::Clear) => ui.prefs.clear(),
                            Some(Action::Event(i)) => ui.prefs.toggle(i),
                            Some(Action::ResetKey) => {
                                ui.eat.config.key = crate::eat::Config::default().key;
                                ui.eat.save();
                            }
                            Some(Action::Reset(high)) => {
                                ui.eat.config.reset(high);
                                ui.eat.save();
                            }
                            Some(Action::LiftLevel(mode, level)) => {
                                ui.lift.configure(mode, Some(level))
                            }
                            Some(Action::Protein(mode)) => ui.lift.configure(mode, None),
                            Some(Action::Treadmill(mode, change)) => {
                                ui.treadmill.configure(mode, change)
                            }
                            Some(Action::UseLift(mode) | Action::UseTreadmill(mode)) => {
                                ui.open = false;
                                ui.startup = false;
                                ui.animating = false;
                                ui.eat.tick(game, &mut ui.stats, None);
                                if matches!(mode, 5 | 6) {
                                    ui.treadmill.start(mode);
                                } else {
                                    ui.lift.start(mode);
                                }
                                SetForegroundWindow(game);
                            }
                            Some(Action::SpeedGoal(high)) => ui.speed.goal(high),
                            Some(Action::SpeedDelay(i)) => {
                                ui.speed.edit = Some((i, String::new()));
                                SetForegroundWindow(hwnd);
                            }
                            Some(Action::ClearSpot(shop)) => ui.save_spot(shop, None),
                            Some(
                                Action::PickSpot(shop)
                                | Action::UseShop(shop)
                                | Action::PreviewSpot(shop),
                            ) => {
                                ui.open = false;
                                ui.startup = false;
                                ui.animating = false;
                                if ui.pressed == Some(Action::PickSpot(shop)) {
                                    if place_picker(picker, game) {
                                        ui.picking = Some(shop);
                                    } else {
                                        ui.open = true;
                                        ui.shop_message(shop, "Restore Roblox to 800 × 599");
                                    }
                                } else {
                                    ui.eat.tick(game, &mut ui.stats, None);
                                    let preview = ui.pressed == Some(Action::PreviewSpot(shop));
                                    match shop {
                                        Shop::Speed => ui.speed.start(preview),
                                        Shop::Solo => {
                                            ui.combat.suspend();
                                            ui.solo.start(preview);
                                            ui.open = !ui.solo.running();
                                        }
                                    }
                                    if !ui.open {
                                        SetForegroundWindow(game);
                                    }
                                }
                            }
                            Some(Action::StopBind) => {
                                ui.stop_binding = !ui.stop_binding;
                                SetForegroundWindow(hwnd);
                            }
                            Some(Action::StopReset) => {
                                ui.eat.config.stop_key = crate::eat::Config::default().stop_key;
                                ui.eat.save();
                            }
                            Some(Action::Bind) => {
                                ui.eat.binding = !ui.eat.binding;
                                SetForegroundWindow(hwnd);
                            }
                            Some(Action::TestFood) => {
                                ui.eat.tick(game, &mut ui.stats, None);
                                ui.combat.suspend();
                                ui.solo.start_food_test();
                                ui.food_report = true;
                                ui.open = false;
                                ui.startup = false;
                                ui.animating = false;
                                SetForegroundWindow(game);
                            }
                            Some(Action::AutoAll) => {
                                let enabled = !ui.eat.config.enabled.into_iter().all(|on| on);
                                ui.eat.config.enabled.fill(enabled);
                                ui.eat.save();
                            }
                            Some(Action::Auto(i)) => {
                                ui.eat.config.enabled[i] = !ui.eat.config.enabled[i];
                                ui.eat.save();
                            }
                            Some(Action::Threshold(high, delta)) => {
                                let config = &mut ui.eat.config;
                                if high {
                                    config.high = config
                                        .high
                                        .saturating_add_signed(delta)
                                        .clamp(config.low + 1, 100);
                                } else {
                                    config.low = config
                                        .low
                                        .saturating_add_signed(delta)
                                        .min(config.high - 1);
                                }
                                ui.eat.save();
                            }
                            Some(Action::Minimize | Action::Title) if ui.open && !ui.animating => {
                                ui.toggle_title();
                                SetForegroundWindow(game);
                            }
                            _ => {}
                        }
                    }
                    ui.pressed = None;
                    ui.moved = false;
                    ui.sync(hwnd);
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                _ => {
                    DispatchMessageW(&msg);
                    continue;
                }
            }
            if msg.message == WM_TIMER || msg.message == WM_LBUTTONUP {
                if !ui.accepts_stop() {
                    crate::eat::windows::release_held_keys();
                }
                ui.process_signals(hwnd);
                if !stop_keys.arm(hwnd, ui.accepts_stop()) && ui.accepts_stop() {
                    // Without a reliable stop signal, do not begin sending game input.
                    ui.open = true;
                    InvalidateRect(hwnd, null_mut(), 0);
                }
            }
            if GetUpdateRect(hwnd, null_mut(), 0) != 0 {
                ui.paint(buffer);
                UpdateWindow(hwnd);
            }
        }
        ui.updates.close_pressed();
        crate::eat::windows::release_held_keys();
        ui.finish_signals();
        ui.stats.tick();
        ui.stats.save();
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
        SelectObject(buffer, previous);
        DeleteObject(bitmap);
        DeleteDC(buffer);
        if let Some(restart) = restart {
            restart.launch()?;
        }
        Ok(())
    }
}

fn click_point(param: LPARAM) -> (i32, i32) {
    (param as i16 as i32, (param >> 16) as i16 as i32)
}

#[test]
fn inactive_title_accepts_the_first_click() {
    assert_eq!(
        unsafe { proc(null_mut(), WM_MOUSEACTIVATE, 0, 0) },
        MA_ACTIVATE as LRESULT
    );
    let (x, y) = click_point((((TITLE / 2) << 16) | (W / 2)) as LPARAM);
    assert_eq!(
        dashboard::target(false, None, (W - BAR) / 2, x, y),
        Some(Action::Title)
    );
    assert_eq!(click_point(0xffff_fffeu32 as LPARAM), (-2, -1));
}

#[test]
fn intro_click_opens_once_and_keeps_normal_title_minimize() {
    let mut ui = Overlay::new(null_mut(), 800).unwrap();
    let (x, y) = (W / 2, TITLE / 2);
    ui.pressed = Some(Action::Title);
    assert!(ui.consume_intro_click(x, y, 100, 110));
    assert!(ui.open && !ui.animating && !ui.startup && ui.pressed.is_none());
    assert!(ui.consume_intro_click(x, y, 250, 260));
    assert!(ui.open && ui.pressed.is_none());
    assert!(!ui.consume_intro_click(x, y, 600, 610));
    assert_eq!(ui.press(x, y), Some(Action::Title));
    ui.toggle_title();
    assert!(!ui.open);
    ui.finish_intro(1000);
    assert!(ui.consume_intro_click(x, y, 990, 1020));
    assert!(ui.open && ui.pressed.is_none());
    assert!(!ui.consume_intro_click(49, y, 1050, 1051));
    assert_eq!(ui.press(49, y), Some(Action::Minimize));
}

#[test]
fn startup_reveals_bar_before_title() {
    assert_eq!(reveal(0.), (20, 0.));
    assert!(reveal(0.21).0 > 20 && reveal(0.21).1 == 0.);
    assert_eq!(reveal(0.86), (BAR, 0.));
    assert_eq!(reveal(1.32), (BAR, 1.));
}

#[test]
fn drag_stays_inside_game() {
    assert_eq!(clamp_center((-20, 700), 800, 599, false), (135, 545));
    assert_eq!(clamp_center((800, 0), 800, 599, true), (448, 0));
}

#[test]
fn collapse_controls_reachable_on_all_pages() {
    let mut ui = Overlay::new(null_mut(), 800).unwrap();
    ui.startup = false;
    ui.animating = false;
    for page in [
        None,
        Some(0),
        Some(1),
        Some(2),
        Some(3),
        Some(4),
        Some(5),
        Some(6),
    ] {
        ui.page = page;
        for expanded in [false, true] {
            ui.expanded_activity = expanded;
            let l = 0;
            assert_eq!(ui.hit(26, TITLE / 2), Some(Action::Close));
            assert_eq!(ui.hit(72, TITLE / 2), None);
            assert_eq!(ui.hit(l + 49, TITLE / 2), Some(Action::Minimize));
            assert_eq!(
                ui.hit(W / 2, TITLE / 2),
                Some(Action::Title),
                "page={page:?} expanded={expanded}"
            );
            assert_eq!(ui.hit(W - l - 24, TITLE / 2), Some(Action::Grip));
            ui.strike.edit = Some((0, "2".to_string()));
            assert_eq!(ui.press(W / 2, TITLE / 2), Some(Action::Title));
            ui.open = false;
            assert_eq!(ui.press(W / 2, TITLE / 2), Some(Action::Title));
            assert_eq!(ui.press(W / 2, TITLE + 20), None);
            for expanded in [true, false, true] {
                assert_eq!(ui.press(W / 2, TITLE / 2), Some(Action::Title));
                ui.toggle_title();
                assert_eq!(ui.open, expanded);
            }
        }
    }
    ui.page = None;
    for section in 0..5 {
        ui.config_open = true;
        ui.scrolling.jump(section);
        assert_eq!(ui.press(W / 2, TITLE / 2), Some(Action::Title));
        assert_eq!(ui.press(49, TITLE / 2), Some(Action::Minimize));
    }
    ui.config_open = false;
}

#[test]
fn striking_controls_reach_only_visible_options() {
    use crate::strike::{Control, Panel};
    let mut ui = Overlay::new(null_mut(), 800).unwrap();
    ui.startup = false;
    ui.animating = false;
    ui.page = Some(0);
    let end = W - 20;
    for panel in [Panel::Adjustment, Panel::Training] {
        ui.strike.act(Control::Tab(panel));
        assert_eq!(
            ui.hit(300, 116),
            Some(Action::Strike(Control::Tab(Panel::Adjustment)))
        );
        assert_eq!(
            ui.hit(510, 116),
            Some(Action::Strike(Control::Tab(Panel::Training)))
        );
        assert_eq!(
            ui.hit(end - 135, 79),
            Some(Action::Strike(Control::DisableLimit))
        );
        assert_eq!(
            ui.hit(end - 81, 79),
            Some(Action::Strike(Control::HighTarget(false)))
        );
        assert_eq!(
            ui.hit(end - 27, 79),
            Some(Action::Strike(Control::HighTarget(true)))
        );
        assert_eq!(ui.hit(end - 27, 94), None);
        match panel {
            Panel::Adjustment => {
                assert_eq!(ui.hit(end - 27, 390), Some(Action::Strike(Control::Auto)));
                assert_eq!(ui.hit(end - 27, 283), Some(Action::Strike(Control::Check)));
            }
            Panel::Training => {
                assert_eq!(
                    ui.hit(end - 27, 390),
                    Some(Action::Strike(Control::FatigueTest))
                );
                assert_eq!(ui.hit(350, 390), Some(Action::Strike(Control::Auto)));
                assert_eq!(ui.hit(350, 260), None);
                assert_eq!(ui.hit(end - 16, 299), None);
            }
        }
    }
    ui.page = Some(1);
    assert_eq!(ui.hit(end - 135, 79), None);
    assert_eq!(ui.hit(end - 81, 79), Some(Action::SpeedGoal(false)));
    assert_eq!(ui.hit(end - 27, 79), Some(Action::SpeedGoal(true)));
    assert_eq!(ui.hit(end - 27, 122), Some(Action::PickSpot(Shop::Speed)));
    for i in 0..5 {
        assert_eq!(
            ui.hit(232 + i * 100, 200),
            Some(Action::SpeedDelay(i as usize))
        );
    }
    assert_eq!(ui.hit(350, 260), None);
    assert_eq!(ui.hit(350, 390), Some(Action::UseShop(Shop::Speed)));
}

#[test]
fn solo_buttons_target_only_its_own_shop() {
    let mut ui = Overlay::new(null_mut(), 800).unwrap();
    ui.startup = false;
    ui.animating = false;
    ui.page = Some(crate::solo::MODE);
    ui.solo.spot = None;
    ui.speed.spot = Some((52, 119));
    let end = W - 20;
    assert_eq!(ui.hit(end - 27, 122), Some(Action::PickSpot(Shop::Solo)));
    assert_eq!(ui.hit(end - 145, 122), None);
    assert_eq!(ui.hit(end - 225, 122), None);
    ui.solo.spot = Some((330, 111));
    assert_eq!(
        ui.hit(end - 145, 122),
        Some(Action::PreviewSpot(Shop::Solo))
    );
    assert_eq!(ui.hit(end - 225, 122), Some(Action::ClearSpot(Shop::Solo)));
    assert_eq!(ui.hit(end - 27, 79), None);
    for i in 0..5 {
        assert_eq!(ui.hit(232 + 100 * i, 200), None);
    }
    assert_eq!(ui.hit(350, 260), None);
    assert_eq!(ui.hit(350, 390), Some(Action::UseShop(Shop::Solo)));
    ui.eat.config.enabled[crate::solo::MODE] = false;
    assert_eq!(ui.hit(end - 100, 258), None);
    ui.eat.config.enabled[crate::solo::MODE] = true;
    assert_eq!(ui.hit(end - 100, 258), None);
    assert_eq!(ui.hit(end - 30, 258), None);
    ui.page = Some(1);
    assert_eq!(ui.hit(end - 100, 258), None);
    assert_eq!(
        ui.hit(end - 145, 122),
        Some(Action::PreviewSpot(Shop::Speed))
    );
    assert_eq!(ui.hit(end - 225, 122), Some(Action::ClearSpot(Shop::Speed)));
}

#[cfg(test)]
unsafe fn save_preview(pixels: *mut std::ffi::c_void, path: &std::ffi::OsStr, name: &str) {
    let data = std::slice::from_raw_parts(pixels.cast::<u8>(), (4 * W * H) as usize);
    let img = image::RgbaImage::from_fn(W as u32, H as u32, |x, y| {
        let i = 4 * (y * W as u32 + x) as usize;
        let (r, g, b) = (data[i + 2], data[i + 1], data[i]);
        image::Rgba([r, g, b, if [r, g, b] == [255, 0, 255] { 0 } else { 255 }])
    });
    std::fs::create_dir_all(path).unwrap();
    img.save(std::path::PathBuf::from(path).join(format!("{name}.png")))
        .unwrap();
}

#[test]
fn native_lifting_panel_and_collapsed_bar() {
    use crate::strike::Panel;
    let mut ui = Overlay::new(null_mut(), 800).unwrap();
    ui.startup = false;
    ui.animating = false;
    let preview = std::env::var_os("LIFT_UI_PREVIEW");
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = W;
        info.bmiHeader.biHeight = -H;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut pixels = null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
        assert!(!bmp.is_null());
        let old = SelectObject(dc, bmp);
        for (mode, panel, kind) in [
            (0, Panel::Adjustment, "power"),
            (0, Panel::Training, "training"),
            (1, Panel::Adjustment, "speed"),
            (2, Panel::Adjustment, "lifting"),
            (3, Panel::Adjustment, "lifting"),
            (4, Panel::Adjustment, "solo"),
            (5, Panel::Adjustment, "treadmill"),
            (6, Panel::Adjustment, "treadmill"),
        ] {
            ui.page = Some(mode);
            ui.strike.panel = panel;
            ui.open = true;
            ui.paint(dc);
            GdiFlush();
            assert_ne!(GetPixel(dc, W / 2, 120), KEY);
            assert_ne!(GetPixel(dc, 8, 120), KEY);
            assert_ne!(GetPixel(dc, W - 9, 120), KEY);
            assert_eq!(GetPixel(dc, 72, TITLE / 2), GetPixel(dc, 95, TITLE / 2));
            if matches!(mode, 5 | 6) {
                assert_eq!(ui.hit(W / 2, 387), Some(Action::UseTreadmill(mode)));
                assert_eq!(
                    ui.hit(260, 120),
                    Some(Action::Treadmill(mode, crate::treadmill::Change::Level(0)))
                );
                assert_eq!(
                    ui.hit(W - 30, 159),
                    Some(Action::Treadmill(
                        mode,
                        crate::treadmill::Change::Pacing(crate::treadmill::Pacing::NoStamCheck)
                    ))
                );
            }
            if let Some(path) = &preview {
                save_preview(pixels, path, &format!("{kind}-{mode}"));
            }
            ui.open = false;
            ui.paint(dc);
            GdiFlush();
            assert_eq!(GetPixel(dc, W / 2, 120), KEY);
            assert_ne!(GetPixel(dc, W / 2, 15), KEY);
        }
        ui.open = true;
        ui.page = None;
        ui.config_open = false;
        for (breakdown, expanded, name) in [
            (false, false, "week"),
            (false, true, "expanded"),
            (true, false, "breakdown"),
        ] {
            ui.breakdown = breakdown;
            ui.expanded_activity = expanded;
            ui.paint(dc);
            GdiFlush();
            assert_eq!(ui.hit(200, 197), Some(Action::DashboardTab(false)));
            assert_eq!(ui.hit(650, 197), Some(Action::DashboardTab(true)));
            assert_eq!(ui.hit(280, 130), None);
            if let Some(path) = &preview {
                save_preview(pixels, path, name);
            }
        }
        if let Some(path) = &preview {
            // Stress the small overlay with long timers, a busy week and saved settings.
            ui.stats.total.modes = [
                1_234 * 3600000,
                8000,
                7000,
                2300000,
                1220000,
                1500000000,
                300000000,
            ];
            ui.stats.session.modes[0] = 8234000;
            ui.stats.total.food = 12345;
            ui.stats.session.food = 123;
            let today = ui.stats.activity.today;
            ui.stats.activity.since = today - 7;
            for (i, n) in [600000, 0, 5234000, 122000, 14400000, 3000000, 3600000]
                .into_iter()
                .enumerate()
            {
                ui.stats
                    .activity
                    .days
                    .insert(today - 6 + i as u32, [n, 0, 0, 0, 0, 0, 0]);
            }
            for (breakdown, name) in [(false, "full-week"), (true, "full-breakdown")] {
                ui.breakdown = breakdown;
                ui.paint(dc);
                GdiFlush();
                save_preview(pixels, path, name);
            }
            ui.page = Some(1);
            ui.speed.spot = Some((748, 529));
            ui.speed.delays[0] = 1250;
            ui.eat.config.high = 100;
            ui.eat.config.low = 45;
            ui.paint(dc);
            GdiFlush();
            save_preview(pixels, path, "configured-speed");
            ui.page = None;
            ui.eat.config = crate::eat::Config::default();
        }
        ui.config_open = true;
        // Exercise advanced settings and reset controls without writing preferences.
        ui.prefs.events = 0b01011001;
        ui.prefs.saved = true;
        ui.prefs.minutes = 45;
        ui.combat.cfg.run_hp = 82;
        ui.combat.cfg.power = 1200;
        ui.combat.cfg.log = crate::combat::LogMode::Stop;
        for (n, (group, wheel)) in [(0, 0), (2, 0), (3, 0), (4, 0), (3, -240), (2, -120), (1, 0)]
            .into_iter()
            .enumerate()
        {
            ui.scrolling.jump(group);
            ui.scrolling.wheel(wheel);
            ui.paint(dc);
            GdiFlush();
            assert_eq!(ui.hit(80, 424), Some(Action::Config));
            assert_eq!(ui.hit(420, 108), Some(Action::Jump(2)));
            assert_eq!(ui.hit(W - 20, 259), Some(Action::Scrollbar));
            assert_eq!(ui.hit(W / 2, 440), None);
            assert_ne!(GetPixel(dc, W / 2, 120), KEY);
            if let Some(path) = std::env::var_os("SETTINGS_PREVIEW") {
                save_preview(pixels, &path, &format!("settings-{n}"));
            }
        }
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
    }
}

#[test]
#[ignore = "Measures timer delivery in an isolated message loop"]
fn measure_lift_scan_interval() {
    for period in [8, 4] {
        measure_period(period);
    }
}
#[cfg(test)]
fn measure_period(period: i32) {
    unsafe {
        let id = SetTimer(null_mut(), 0, 16, None);
        assert_ne!(id, 0);
        let mut msg = MSG::default();
        let mut last = std::time::Instant::now();
        let mut samples = Vec::new();
        let mut clock = lift_clock::LiftClock::default();
        while samples.len() < 80 {
            assert!(clock.next(null_mut(), &mut msg, Some(period)));
            if msg.message != WM_TIMER {
                continue;
            }
            samples.push(last.elapsed().as_micros());
            last = std::time::Instant::now();
        }
        KillTimer(null_mut(), id);
        samples.sort_unstable();
        println!(
            "80 intervals at {period}ms: median {}us, p95 {}us",
            samples[40], samples[76]
        );
        assert!(samples[40] < (period as u128 + 5) * 1000);
    }
}
