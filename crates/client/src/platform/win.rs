use super::*;
use crate::codec::{Captured, frame_len};
use anyhow::{Context, bail};
use std::time::Instant;
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dxgi::{Common::*, *},
            Gdi::*,
        },
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::Interface,
};

mod display;
pub(super) mod sound;
pub(super) mod timers;

pub(super) fn open() -> Result<Desktop> {
    let _dpi = PhysicalPixels::enter();
    Ok(Desktop {
        capture: Box::new(Screen::open()?),
        input: Controls::new(Box::new(KeyboardMouse)),
        // Several monitors would have to be arranged anew.
        display: (unsafe { GetSystemMetrics(SM_CMONITORS) } == 1)
            .then(|| Box::new(display::Monitor::open()) as _),
        clipboard: Default::default(),
    })
}

struct PhysicalPixels(DPI_AWARENESS_CONTEXT);
impl PhysicalPixels {
    fn enter() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}
impl Drop for PhysicalPixels {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe {
                let _ = SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
}

struct Duplication {
    output: IDXGIOutputDuplication,
    context: ID3D11DeviceContext,
    staging: ID3D11Texture2D,
    /// Whether the pointer is on this screen and not in the picture yet.
    pointer_apart: bool,
    waited: Duration,
}

impl Duplication {
    fn new(width: u32, height: u32) -> Result<Self> {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.context(t!("error.windows.device"))?;
            let adapter = device.cast::<IDXGIDevice>()?.GetAdapter()?;
            let mut i = 0;
            let monitor = loop {
                let output = adapter.EnumOutputs(i)?;
                let desc = output.GetDesc()?;
                let rect = desc.DesktopCoordinates;
                if desc.AttachedToDesktop.as_bool()
                    && rect.left == 0
                    && rect.top == 0
                    && rect.right as u32 == width
                    && rect.bottom as u32 == height
                    && desc.Rotation == DXGI_MODE_ROTATION_IDENTITY
                {
                    break output;
                }
                i += 1;
            };
            let output = monitor.cast::<IDXGIOutput1>()?.DuplicateOutput(&device)?;
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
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
            };
            let mut staging = None;
            device.CreateTexture2D(&desc, None, Some(&mut staging))?;
            Ok(Self {
                output,
                context: context.context(t!("error.windows.context"))?,
                staging: staging.context(t!("error.windows.texture"))?,
                pointer_apart: true,
                waited: Duration::ZERO,
            })
        }
    }

    /// None denotes an unchanged screen. True asks GDI to composite the separate pointer.
    fn copy(&mut self, canvas: &mut Canvas, wait: Duration) -> Result<Option<bool>> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        let wait = wait.as_millis() as u32;
        let idle = Instant::now();
        unsafe {
            let next = self.output.AcquireNextFrame(wait, &mut info, &mut resource);
            self.waited += idle.elapsed();
            if let Err(e) = next {
                if e.code() == DXGI_ERROR_WAIT_TIMEOUT {
                    return Ok(None);
                }
                return Err(e).context(t!("error.windows.screen"));
            }
            // Pictures without news of the pointer say nothing about it.
            if info.LastMouseUpdateTime != 0 {
                self.pointer_apart = info.PointerPosition.Visible.as_bool();
            }
            // Queue the GPU copy before releasing the acquired surface, even on errors.
            let result = resource
                .context(t!("error.windows.resource"))
                .and_then(|r| Ok(r.cast::<ID3D11Texture2D>()?));
            if let Ok(texture) = &result {
                self.context.CopyResource(&self.staging, texture);
            }
            self.output.ReleaseFrame()?;
            result?;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let stride = mapped.RowPitch as usize;
            let row = canvas.width as usize * 4;
            let valid = !mapped.pData.is_null() && stride >= row;
            if valid {
                let from = mapped.pData.cast::<u8>();
                for y in 0..canvas.height as usize {
                    std::ptr::copy_nonoverlapping(
                        from.add(y * stride),
                        canvas.pixels.add(y * row),
                        row,
                    );
                }
            }
            self.context.Unmap(&self.staging, 0);
            ensure!(valid, t!("error.windows.row_size"));
        }
        Ok(Some(self.pointer_apart))
    }
}

struct Screen {
    /// The resolution of the monitor. Pictures leave out an odd last line or column.
    shown: (u32, u32),
    width: u32,
    height: u32,
    backend: Option<Duplication>,
    canvas: Option<Canvas>,
    pointer_hidden: Option<bool>,
}

fn lost(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<windows::core::Error>()
        .is_some_and(|e| e.code() == DXGI_ERROR_ACCESS_LOST)
}

fn resolution() -> (u32, u32) {
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    (w as u32, h as u32)
}

impl Screen {
    fn reopen(&mut self) -> Result<()> {
        // Windows lets a program have only one of these at a time.
        self.backend = None;
        *self = Self::open()?;
        Ok(())
    }

    fn open() -> Result<Self> {
        let shown = resolution();
        let (width, height) = (shown.0 & !1, shown.1 & !1);
        frame_len(width, height)?;
        let backend = match Duplication::new(shown.0, shown.1) {
            Ok(capture) => Some(capture),
            Err(e) => {
                eprintln!("{}", t!("status.windows.gdi", reason = e));
                None
            }
        };
        Ok(Self {
            shown,
            width,
            height,
            backend,
            canvas: None,
            pointer_hidden: None,
        })
    }
}

impl Capture for Screen {
    fn picture(&mut self, wait: Duration) -> Result<Option<Picture>> {
        let _dpi = PhysicalPixels::enter();
        if resolution() != self.shown {
            // The last picture may still be in use. It keeps its own memory.
            self.reopen()?;
        }
        if self.canvas.is_none() {
            self.canvas = Some(Canvas::new(self.width, self.height)?);
        }
        let canvas = self.canvas.as_mut().unwrap();
        let pointer_apart = match &mut self.backend {
            Some(d) => match d.copy(canvas, wait) {
                Ok(Some(apart)) => apart,
                Ok(None) => return Ok(None),
                // Windows ends every capture when the resolution changes.
                Err(e) if lost(&e) => {
                    self.reopen()?;
                    return Ok(None);
                }
                Err(e) => return Err(e),
            },
            None => {
                canvas.blit()?;
                true
            }
        };
        let pointer = pointer();
        self.pointer_hidden = pointer.map(|(_, hidden)| hidden);
        if let Some((cursor, false)) = pointer
            && pointer_apart
        {
            canvas.cursor(cursor)
        }
        Ok(Some(Picture::Memory(canvas.frame()?)))
    }

    fn pointer_hidden(&self) -> Option<bool> {
        self.pointer_hidden
    }

    fn take_waited(&mut self) -> Duration {
        let backend = self.backend.as_mut();
        backend.map_or(Duration::ZERO, |d| std::mem::take(&mut d.waited))
    }
}

/// The pointer, and whether a program hides it.
fn pointer() -> Option<(CURSORINFO, bool)> {
    let mut cursor = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetCursorInfo(&mut cursor) }.ok()?;
    // Windows also hides the pointer of a computer without a mouse, or after a touch. The
    // controller needs to see it then.
    let shown = cursor.flags == CURSOR_SHOWING || cursor.flags == CURSOR_SUPPRESSED;
    let has_mouse = unsafe { GetSystemMetrics(SM_MOUSEPRESENT) } != 0;
    Some((cursor, !shown && has_mouse))
}

// A top-down BGRA bitmap shared by the fallback capture and pointer compositing.
// It is created lazily on the capture worker, never shared or used concurrently.
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    width: u32,
    height: u32,
    pixels: *mut u8,
}
unsafe impl Send for Canvas {}

struct Primary(HDC);
impl Primary {
    fn acquire() -> Result<Self> {
        let dc = unsafe { GetDC(None) };
        ensure!(!dc.is_invalid(), t!("error.windows.desktop"));
        Ok(Self(dc))
    }
}
impl Drop for Primary {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseDC(None, self.0);
        }
    }
}

impl Canvas {
    fn new(width: u32, height: u32) -> Result<Self> {
        let primary = Primary::acquire()?;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        unsafe {
            let bitmap =
                CreateDIBSection(Some(primary.0), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let dc = CreateCompatibleDC(Some(primary.0));
            if dc.is_invalid() || bits.is_null() {
                if !dc.is_invalid() {
                    let _ = DeleteDC(dc);
                }
                let _ = DeleteObject(bitmap.into());
                bail!(t!("error.windows.bitmap"));
            }
            let previous = SelectObject(dc, bitmap.into());
            if previous.is_invalid() {
                let _ = DeleteDC(dc);
                let _ = DeleteObject(bitmap.into());
                bail!(t!("error.windows.select_bitmap"));
            }
            Ok(Self {
                width,
                height,
                dc,
                bitmap,
                previous,
                pixels: bits.cast(),
            })
        }
    }
    fn blit(&mut self) -> Result<()> {
        let src = Primary::acquire()?;
        unsafe {
            BitBlt(
                self.dc,
                0,
                0,
                self.width as i32,
                self.height as i32,
                Some(src.0),
                0,
                0,
                SRCCOPY | CAPTUREBLT,
            )?;
        }
        Ok(())
    }
    fn cursor(&mut self, mut cursor: CURSORINFO) {
        let mut icon = ICONINFO::default();
        unsafe {
            if cursor.hCursor.is_invalid() {
                cursor.hCursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
            }
            let handle = HICON(cursor.hCursor.0);
            if GetIconInfo(handle, &mut icon).is_err() {
                return;
            }
            let _ = DrawIconEx(
                self.dc,
                cursor.ptScreenPos.x - icon.xHotspot as i32,
                cursor.ptScreenPos.y - icon.yHotspot as i32,
                handle,
                0,
                0,
                0,
                None,
                DI_NORMAL,
            );
            for bitmap in [icon.hbmColor, icon.hbmMask] {
                if !bitmap.is_invalid() {
                    let _ = DeleteObject(bitmap.into());
                }
            }
        }
    }
    fn frame(&self) -> Result<Captured> {
        let size = frame_len(self.width, self.height)?;
        unsafe {
            ensure!(GdiFlush().as_bool(), t!("error.windows.draw"));
            let bgra = std::slice::from_raw_parts(self.pixels, size).to_vec();
            Ok(Captured {
                width: self.width,
                height: self.height,
                bgra: bgra.into(),
            })
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.dc, self.previous);
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

struct KeyboardMouse;

fn send(input: INPUT) -> Result<()> {
    ensure!(
        unsafe { SendInput(&[input], size_of::<INPUT>() as i32) } == 1,
        t!("error.windows.input")
    );
    Ok(())
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) -> Result<()> {
    send(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                ..Default::default()
            },
        },
    })
}

impl Inject for KeyboardMouse {
    fn motion(&mut self, x: u16, y: u16) -> Result<()> {
        mouse(
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
            x.into(),
            y.into(),
            0,
        )
    }
    fn shift(&mut self, dx: i16, dy: i16) -> Result<()> {
        mouse(MOUSEEVENTF_MOVE, dx.into(), dy.into(), 0)
    }
    fn button(&mut self, button: u8, down: bool) -> Result<()> {
        if let 3 | 4 = button {
            let flag = if down {
                MOUSEEVENTF_XDOWN
            } else {
                MOUSEEVENTF_XUP
            };
            // The first side button is 1 and the second one 2.
            return mouse(flag, 0, 0, i32::from(button) - 2);
        }
        let flag = match (button, down) {
            (0, true) => MOUSEEVENTF_LEFTDOWN,
            (0, false) => MOUSEEVENTF_LEFTUP,
            (1, true) => MOUSEEVENTF_MIDDLEDOWN,
            (1, false) => MOUSEEVENTF_MIDDLEUP,
            (2, true) => MOUSEEVENTF_RIGHTDOWN,
            (2, false) => MOUSEEVENTF_RIGHTUP,
            _ => bail!(t!("error.capture.mouse_button")),
        };
        mouse(flag, 0, 0, 0)
    }
    fn key(&mut self, code: u16, down: bool) -> Result<()> {
        let mut key = KEYBDINPUT::default();
        if code == 119 {
            key.wVk = VK_PAUSE;
        } else {
            let (scan, extended) = scan_code(code).context(t!("error.windows.key"))?;
            key.wScan = scan;
            key.dwFlags = KEYEVENTF_SCANCODE;
            if extended {
                key.dwFlags |= KEYEVENTF_EXTENDEDKEY;
            }
        }
        if !down {
            key.dwFlags |= KEYEVENTF_KEYUP;
        }
        send(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: key },
        })
    }
    fn scroll(&mut self, dx: i16, dy: i16) -> Result<()> {
        if dy != 0 {
            mouse(MOUSEEVENTF_WHEEL, 0, 0, -i32::from(dy) * 120)?;
        }
        if dx != 0 {
            mouse(MOUSEEVENTF_HWHEEL, 0, 0, i32::from(dx) * 120)?;
        }
        Ok(())
    }
}

#[test]
#[ignore = "needs a Windows desktop on a graphics card"]
fn a_capture_waits_for_the_screen_to_change() -> Result<()> {
    const MOMENT: Duration = Duration::from_millis(200);
    let mut screen = Screen::open()?;
    ensure!(screen.backend.is_some(), "the screen has no graphics card");
    let end = Instant::now() + Duration::from_secs(10);
    while screen.picture(MOMENT)?.is_some() {
        ensure!(Instant::now() < end, "the screen never rests");
    }
    assert!(screen.take_waited() >= MOMENT);

    let start = Instant::now();
    let mover = std::thread::spawn(|| {
        std::thread::sleep(MOMENT / 4);
        mouse(MOUSEEVENTF_MOVE, 5, 5, 0)
    });
    assert!(screen.picture(MOMENT)?.is_some());
    assert!(start.elapsed() < MOMENT * 3 / 4, "{:?}", start.elapsed());
    mover.join().unwrap()
}
