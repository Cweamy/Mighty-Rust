use crate::{HWND, dimensions};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::*,
    Storage::Xps::PrintWindow,
    UI::WindowsAndMessaging::{GetForegroundWindow, IsIconic, WindowFromPoint},
};

/// Coordinates are relative to the 800 x 599 client, never the desktop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Area {
    pub const CLIENT: Self = Self {
        x: 0,
        y: 0,
        w: 800,
        h: 599,
    };
    pub fn valid(self) -> bool {
        (1..=800).contains(&self.w)
            && (1..=599).contains(&self.h)
            && (0..=800 - self.w).contains(&self.x)
            && (0..=599 - self.h).contains(&self.y)
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
    pub fn len(self) -> usize {
        (self.w * self.h * 4) as usize
    }
}

// Keep desktop reads inside the visible game. Payment, recording and any
// obstructed window always take the window-only path.
pub(crate) fn visible_origin(game: HWND, area: Area) -> Option<POINT> {
    if !area.valid() || game.is_null() || dimensions(game).ok()?.0 != (800, 599) {
        return None;
    }
    unsafe {
        let mut origin = POINT::default();
        if IsIconic(game) != 0
            || GetForegroundWindow() != game
            || ClientToScreen(game, &mut origin) == 0
        {
            return None;
        }
        for (x, y) in [
            (32, 76),
            (768, 76),
            (128, 123),
            (400, 300),
            (400, 438),
            (32, 555),
            (768, 555),
        ] {
            if WindowFromPoint(POINT {
                x: origin.x + x,
                y: origin.y + y,
            }) != game
            {
                return None;
            }
        }
        Some(POINT {
            x: origin.x + area.x,
            y: origin.y + area.y,
        })
    }
}

// Reuse the DIBs rather than allocating a fresh bitmap each tick.
struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}
impl Surface {
    fn new(w: i32, h: i32) -> Option<Self> {
        if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > 16_777_216 {
            return None;
        }
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w;
            info.bmiHeader.biHeight = -h;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            if old.is_null() || bits.is_null() {
                DeleteDC(dc);
                DeleteObject(bitmap);
                return None;
            }
            Some(Self {
                dc,
                bitmap,
                old,
                bits: bits.cast(),
                w,
                h,
            })
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
#[derive(Default)]
pub(crate) struct Capture {
    source: Option<Surface>,
    output: Option<Surface>,
    region: Option<Surface>,
}
impl Capture {
    pub(crate) fn client_region(&mut self, game: HWND, area: Area) -> Option<&[u8]> {
        let origin = visible_origin(game, area)?;
        let slot = if area == Area::CLIENT {
            &mut self.source
        } else {
            &mut self.region
        };
        if slot.as_ref().is_none_or(|s| (s.w, s.h) != (area.w, area.h)) {
            *slot = Surface::new(area.w, area.h);
        }
        let dst = slot.as_ref()?;
        unsafe {
            let dc = GetDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let ok = BitBlt(
                dst.dc, 0, 0, area.w, area.h, dc, origin.x, origin.y, SRCCOPY,
            );
            ReleaseDC(null_mut(), dc);
            if ok == 0 || GdiFlush() == 0 {
                return None;
            }
            Some(std::slice::from_raw_parts(dst.bits, area.len()))
        }
    }
    pub(crate) fn frame(&mut self, game: HWND) -> Option<&[u8]> {
        self.window_frame(game, true)
    }
    pub(crate) fn exact_frame(&mut self, game: HWND) -> Option<&[u8]> {
        self.window_frame(game, false)
    }
    fn window_frame(&mut self, game: HWND, allow_scaling: bool) -> Option<&[u8]> {
        if game.is_null() || unsafe { IsIconic(game) } != 0 {
            return None;
        }
        let ((w, h), _) = dimensions(game).ok()?;
        if !allow_scaling && (w, h) != (800, 599) {
            return None;
        }
        if self.source.as_ref().is_none_or(|s| (s.w, s.h) != (w, h)) {
            self.source = Surface::new(w, h);
            self.output = None;
        }
        let src = self.source.as_ref()?;
        unsafe {
            // A blank or partial PrintWindow must not leave a prior tool, meter
            // or paid button visible to exact-size image checks.
            if !allow_scaling && PatBlt(src.dc, 0, 0, w, h, BLACKNESS) == 0 {
                return None;
            }
            if PrintWindow(game, src.dc, 3) == 0 {
                return None;
            }
            let pixels = if (w, h) == (800, 599) {
                src.bits
            } else {
                if self.output.is_none() {
                    let dst = Surface::new(800, 599)?;
                    PatBlt(dst.dc, 0, 0, 800, 599, BLACKNESS);
                    SetStretchBltMode(dst.dc, COLORONCOLOR);
                    self.output = Some(dst);
                }
                let dst = self.output.as_ref()?;
                let scale = (800. / w as f64).min(599. / h as f64);
                let width = (w as f64 * scale).round() as i32;
                let height = (h as f64 * scale).round() as i32;
                if StretchBlt(
                    dst.dc,
                    (800 - width) / 2,
                    (599 - height) / 2,
                    width,
                    height,
                    src.dc,
                    0,
                    0,
                    w,
                    h,
                    SRCCOPY,
                ) == 0
                {
                    return None;
                }
                dst.bits
            };
            // The returned borrow prevents reuse or deletion until the pipe write ends.
            if GdiFlush() == 0 {
                return None;
            }
            Some(std::slice::from_raw_parts(pixels, 800 * 599 * 4))
        }
    }
}
