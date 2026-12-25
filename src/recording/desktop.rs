//! On-demand desktop duplication on the output containing the whole game.
//! Only the requested client rectangle is staged and copied into CPU memory.
use crate::{
    HWND,
    recording::capture::{Area, visible_origin},
};
use ::windows::{
    Win32::{
        Foundation::{HMODULE, RECT},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
    core::Interface,
};
use windows_sys::Win32::{
    Foundation::POINT,
    System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
};

pub(crate) enum Sample<'a> {
    Pixels(&'a [u8]),
    Unchanged,
}

pub(crate) struct Desktop {
    bounds: RECT,
    frequency: i64,
    present: i64,
    output: IDXGIOutputDuplication,
    context: ID3D11DeviceContext,
    staging: ID3D11Texture2D,
    bytes: Vec<u8>,
}

fn source(bounds: RECT, origin: POINT, area: Area) -> Option<D3D11_BOX> {
    if !area.valid()
        || origin.x < bounds.left
        || origin.y < bounds.top
        || origin.x + area.w > bounds.right
        || origin.y + area.h > bounds.bottom
    {
        return None;
    }
    let left = (origin.x - bounds.left) as u32;
    let top = (origin.y - bounds.top) as u32;
    Some(D3D11_BOX {
        left,
        top,
        front: 0,
        right: left + area.w as u32,
        bottom: top + area.h as u32,
        back: 1,
    })
}

impl Desktop {
    pub(crate) fn open(origin: POINT) -> Option<Self> {
        unsafe {
            let mut frequency = 0;
            if QueryPerformanceFrequency(&mut frequency) == 0 || frequency <= 0 {
                return None;
            }
            let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
            for i in 0.. {
                let adapter = factory.EnumAdapters1(i).ok()?;
                for j in 0.. {
                    let Ok(output) = adapter.EnumOutputs(j) else {
                        break;
                    };
                    let Ok(desc) = output.GetDesc() else { continue };
                    if !desc.AttachedToDesktop.as_bool()
                        || desc.Rotation != DXGI_MODE_ROTATION_IDENTITY
                        || source(desc.DesktopCoordinates, origin, Area::CLIENT).is_none()
                    {
                        continue;
                    }
                    let (mut device, mut context) = (None, None);
                    D3D11CreateDevice(
                        &adapter,
                        D3D_DRIVER_TYPE_UNKNOWN,
                        HMODULE::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        None,
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut context),
                    )
                    .ok()?;
                    let device = device?;
                    let output = output
                        .cast::<IDXGIOutput1>()
                        .ok()?
                        .DuplicateOutput(&device)
                        .ok()?;
                    let mut staging = None;
                    device
                        .CreateTexture2D(
                            &D3D11_TEXTURE2D_DESC {
                                Width: 800,
                                Height: 599,
                                MipLevels: 1,
                                ArraySize: 1,
                                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                SampleDesc: DXGI_SAMPLE_DESC {
                                    Count: 1,
                                    Quality: 0,
                                },
                                Usage: D3D11_USAGE_STAGING,
                                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                                ..Default::default()
                            },
                            None,
                            Some(&mut staging),
                        )
                        .ok()?;
                    return Some(Self {
                        bounds: desc.DesktopCoordinates,
                        frequency,
                        present: 0,
                        output,
                        context: context?,
                        staging: staging?,
                        bytes: vec![0; Area::CLIENT.len()],
                    });
                }
            }
            None
        }
    }

    pub(crate) fn age_us(&self) -> i64 {
        let mut now = 0;
        if unsafe { QueryPerformanceCounter(&mut now) } == 0 {
            return i64::MAX;
        }
        (now - self.present).saturating_mul(1_000_000) / self.frequency
    }

    /// A zero timeout never waits for the next refresh. Do not reuse old pixels
    /// for a key press when only the cursor changed or no frame arrived.
    pub(crate) fn read(&mut self, game: HWND, area: Area) -> Option<Sample<'_>> {
        let origin = visible_origin(game, area)?;
        if area != Area::CLIENT {
            // Revalidate the whole window if it moved after the device opened.
            source(
                self.bounds,
                POINT {
                    x: origin.x - area.x,
                    y: origin.y - area.y,
                },
                Area::CLIENT,
            )?;
        }
        let region = source(self.bounds, origin, area)?;
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource = None;
            if let Err(e) = self.output.AcquireNextFrame(0, &mut info, &mut resource) {
                return (e.code() == DXGI_ERROR_WAIT_TIMEOUT).then_some(Sample::Unchanged);
            }
            // Every successful Acquire gets a Release, even if the output changed.
            self.present = info.LastPresentTime;
            // A prewarmed device can still hold an old frame from a prior menu.
            let copied = if self.present == 0 || self.age_us() > 100_000 {
                Some(false)
            } else {
                resource
                    .and_then(|r| r.cast::<ID3D11Texture2D>().ok())
                    .and_then(|texture| {
                        let mut desc = D3D11_TEXTURE2D_DESC::default();
                        texture.GetDesc(&mut desc);
                        if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
                            || region.right > desc.Width
                            || region.bottom > desc.Height
                        {
                            return None;
                        }
                        self.context.CopySubresourceRegion(
                            &self.staging,
                            0,
                            0,
                            0,
                            0,
                            &texture,
                            0,
                            Some(&region),
                        );
                        Some(true)
                    })
            };
            self.output.ReleaseFrame().ok()?;
            if !copied? {
                return Some(Sample::Unchanged);
            }
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
                .ok()?;
            let bytes = &mut self.bytes[..area.len()];
            let width = area.w as usize * 4;
            let stride = map.RowPitch as usize;
            let valid = !map.pData.is_null() && stride >= width;
            if valid {
                for (y, dst) in bytes.chunks_exact_mut(width).enumerate() {
                    // Read only the copied columns. Mapped row padding is unspecified.
                    std::ptr::copy_nonoverlapping(
                        map.pData.cast::<u8>().add(y * stride),
                        dst.as_mut_ptr(),
                        width,
                    );
                }
            }
            self.context.Unmap(&self.staging, 0);
            if !valid {
                return None;
            }
            // A device stall during Map can also make a frame too old to act on.
            if self.age_us() > 100_000 {
                return Some(Sample::Unchanged);
            }
            Some(Sample::Pixels(&self.bytes[..area.len()]))
        }
    }
}

// Building a D3D device can take hundreds of milliseconds. Warm it off the UI
// thread while training starts. Normal captures continue during setup.
#[derive(Default)]
pub(crate) enum Stream {
    #[default]
    Idle,
    Opening(std::thread::JoinHandle<Option<Desktop>>),
    Active(Desktop),
    Unavailable,
}
impl Stream {
    /// A user of a short-lived sample can never retain the reusable GPU buffer.
    pub(crate) fn inspect<T>(
        &mut self,
        game: HWND,
        area: Area,
        read: impl FnOnce(&[u8]) -> Option<T>,
    ) -> Option<T> {
        self.prepare(game);
        let Self::Active(dx) = self else {
            return None;
        };
        match dx.read(game, area) {
            Some(Sample::Pixels(bytes)) => read(bytes),
            Some(Sample::Unchanged) => None,
            None => {
                *self = Self::Unavailable;
                None
            }
        }
    }
    pub fn prepare(&mut self, game: HWND) {
        match self {
            Self::Idle => {
                let Some(origin) = visible_origin(game, Area::CLIENT) else {
                    return;
                };
                *self = std::thread::Builder::new()
                    .name("game-capture".into())
                    .spawn(move || Desktop::open(origin))
                    .map_or(Self::Unavailable, Self::Opening);
            }
            Self::Opening(job) if job.is_finished() => {
                if let Self::Opening(done) = std::mem::replace(self, Self::Unavailable)
                    && let Ok(Some(dx)) = done.join()
                {
                    *self = Self::Active(dx);
                }
            }
            _ => {}
        }
    }
}

#[test]
fn copy_region_stays_inside_client_and_single_monitor() {
    let bounds = RECT {
        left: -1920,
        top: -120,
        right: 0,
        bottom: 960,
    };
    let p = POINT { x: -900, y: 200 };
    let b = source(bounds, p, Area::CLIENT).unwrap();
    assert_eq!((b.left, b.top, b.right, b.bottom), (1020, 320, 1820, 919));
    assert!(source(bounds, POINT { x: -740, y: 200 }, Area::CLIENT).is_none());
    assert!(source(bounds, POINT { x: -900, y: 362 }, Area::CLIENT).is_none());
    assert!(source(bounds, POINT { x: -1921, y: 200 }, Area::CLIENT).is_none());
    for a in [
        Area {
            x: -1,
            ..Area::CLIENT
        },
        Area {
            h: 0,
            ..Area::CLIENT
        },
        Area {
            y: 1,
            ..Area::CLIENT
        },
        Area {
            w: 801,
            ..Area::CLIENT
        },
    ] {
        assert!(source(bounds, p, a).is_none());
    }
}

#[test]
fn absent_window_does_not_open_a_desktop_stream() {
    let mut stream = Stream::default();
    assert!(
        stream
            .inspect(std::ptr::null_mut(), Area::CLIENT, |_| Some(1))
            .is_none()
    );
    assert!(matches!(stream, Stream::Idle));
}
