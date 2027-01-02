use crate::codec::{
    Captured, Picture, frame_len,
    simd::{add_alpha, swap_red_and_blue},
};
#[cfg(ffmpeg)]
use crate::codec::{Card, Plane, render_nodes};
use anyhow::{Result, ensure};
use bytes::{Bytes, BytesMut};
use std::{
    ffi::c_void,
    os::fd::{FromRawFd, IntoRawFd, OwnedFd},
    ptr::{self, NonNull},
    time::{Duration, Instant},
};

/// The layout of `Shared` in pipewire.c.
#[repr(C)]
#[derive(Default)]
struct Shared {
    modifier: u64,
    count: u32,
    fds: [i32; 4],
    offsets: [u32; 4],
    strides: [u32; 4],
}

unsafe extern "C" {
    fn rd_pw_open(fd: i32, node: u32, fps: u32) -> *mut c_void;
    fn rd_pw_agree(p: *mut c_void, fps: u32, layouts: u32) -> i32;
    fn rd_pw_acquire(
        p: *mut c_void,
        wait_ns: i64,
        data: *mut *const u8,
        w: *mut u32,
        h: *mut u32,
        stride: *mut i32,
        shared: *mut Shared,
    ) -> i32;
    fn rd_pw_release(p: *mut c_void);
    fn rd_pw_take_overwritten(p: *mut c_void) -> u32;
    fn rd_pw_close(p: *mut c_void);
}

#[cfg(ffmpeg)]
const ON_CARD: i32 = 6;

pub(super) struct Stream {
    raw: NonNull<c_void>,
    frames: Frames,
    fps: u32,
    layouts: u32,
    pub waited: Duration,
}

#[derive(Default)]
struct Frames([Bytes; 2]);

// The PipeWire thread loop owns its callbacks. Its mutex protects the one
// outstanding buffer and we move the unique handle only between reads.
unsafe impl Send for Stream {}

impl Drop for Stream {
    fn drop(&mut self) {
        unsafe { rd_pw_close(self.raw.as_ptr()) }
    }
}

struct Borrowed<'a>(&'a mut NonNull<c_void>);
impl Drop for Borrowed<'_> {
    fn drop(&mut self) {
        unsafe { rd_pw_release(self.0.as_ptr()) }
    }
}

impl Stream {
    pub fn take_overwritten(&mut self) -> u32 {
        unsafe { rd_pw_take_overwritten(self.raw.as_ptr()) }
    }
    pub fn open(fd: OwnedFd, node: u32, fps: u32) -> Result<Self> {
        let stream = unsafe { rd_pw_open(fd.into_raw_fd(), node, fps) };
        Ok(Self {
            raw: NonNull::new(stream).ok_or_else(|| anyhow::anyhow!(t!("error.pipewire.open")))?,
            frames: Frames::default(),
            fps,
            layouts: 0,
            waited: Duration::ZERO,
        })
    }
    pub fn pace(&mut self, fps: u32) -> Result<()> {
        self.agree(fps, self.layouts)
    }
    /// Asks for pictures that stay on the graphics card. Others may come all the same.
    #[cfg(ffmpeg)]
    pub fn keep_on_card(&mut self, on: bool) -> Result<()> {
        // With one card the picture is surely read by the card that drew it.
        let layouts = match render_nodes().len() {
            _ if !on => 0,
            1 => 2,
            _ => 1,
        };
        if layouts == self.layouts {
            return Ok(());
        }
        self.agree(self.fps, layouts)
    }
    fn agree(&mut self, fps: u32, layouts: u32) -> Result<()> {
        (self.fps, self.layouts) = (fps, layouts);
        let agreed = unsafe { rd_pw_agree(self.raw.as_ptr(), fps, layouts) };
        ensure!(agreed >= 0, t!("error.pipewire.stopped"));
        Ok(())
    }
    pub fn read(&mut self, wait: Duration) -> Result<Option<Picture>> {
        let (mut data, mut shared) = (ptr::null(), Shared::default());
        let (mut w, mut h, mut stride) = (0, 0, 0);
        let wait_ns = wait.as_nanos().min(i64::MAX as u128) as i64;
        let idle = Instant::now();
        let format = unsafe {
            rd_pw_acquire(
                self.raw.as_ptr(),
                wait_ns,
                &mut data,
                &mut w,
                &mut h,
                &mut stride,
                &mut shared,
            )
        };
        self.waited += idle.elapsed();
        if format == 0 {
            return Ok(None);
        }
        let fds = shared.fds.into_iter().take(shared.count as usize);
        // The native side made these copies for this call.
        let fds: Vec<_> = fds.map(|fd| unsafe { OwnedFd::from_raw_fd(fd) }).collect();
        ensure!(format > 0, t!("error.pipewire.stopped"));
        #[cfg(ffmpeg)]
        if format == ON_CARD {
            let places = shared.offsets.into_iter().zip(shared.strides);
            let planes = fds.into_iter().zip(places);
            let card = Card {
                width: w,
                height: h,
                device: None,
                modifier: shared.modifier,
                planes: planes
                    .map(|(fd, (offset, stride))| Plane { fd, offset, stride })
                    .collect(),
            };
            return Ok(Some(Picture::Card {
                width: w & !1,
                height: h & !1,
                card: card.into(),
            }));
        }
        let _buffer = Borrowed(&mut self.raw);
        let step = stride.unsigned_abs() as usize;
        // The native side checks the full extent and holds the loop lock until release.
        let pixels = unsafe { std::slice::from_raw_parts(data, step * h as usize) };
        let frame = self.frames.copy(pixels, w, h, stride, format)?;
        Ok(Some(frame.into()))
    }
}

impl Frames {
    fn copy(
        &mut self,
        pixels: &[u8],
        w: u32,
        h: u32,
        stride: i32,
        format: i32,
    ) -> Result<Captured> {
        let (width, height) = (w & !1, h & !1);
        let len = frame_len(width, height)?;
        // A held image can remain in the encoder beyond the following capture.
        let mut slot = self.0.iter_mut().find(|s| s.is_unique() || s.is_empty());
        let mut bgra = slot
            .as_deref_mut()
            .filter(|s| s.len() == len)
            .and_then(|s| std::mem::take(s).try_into_mut().ok())
            .unwrap_or_else(|| BytesMut::with_capacity(len));
        let step = stride.unsigned_abs() as usize;
        if format >= 4 && stride == width as i32 * 4 {
            bgra.clear();
            bgra.extend_from_slice(&pixels[..len]);
        } else {
            bgra.resize(len, 0);
            for (row, out) in bgra.chunks_exact_mut(width as usize * 4).enumerate() {
                let y = if stride < 0 {
                    h as usize - 1 - row
                } else {
                    row
                };
                let line = &pixels[y * step..(y + 1) * step];
                if format >= 4 {
                    out.copy_from_slice(&line[..out.len()])
                } else {
                    add_alpha(line, out)
                }
            }
        }
        if matches!(format, 2 | 5) {
            swap_red_and_blue(&mut bgra);
        }
        let bgra = bgra.freeze();
        if let Some(slot) = slot {
            *slot = bgra.clone();
        }
        Ok(Captured {
            width,
            height,
            bgra,
        })
    }
}

#[test]
fn pipewire_keeps_published_pixels_and_reuses_released_storage() -> Result<()> {
    let mut frames = Frames::default();
    let line = |n| [n; 16 * 16 * 4];
    let a = frames.copy(&line(15), 16, 16, 64, 4)?;
    let b = frames.copy(&line(20), 16, 16, 64, 4)?;
    let c = frames.copy(&line(25), 16, 16, 64, 4)?;
    assert!(!b.bgra.is_unique());
    assert!(c.bgra.is_unique());
    let addr = b.bgra.as_ptr();
    drop(b);
    let d = frames.copy(&line(30), 16, 16, 64, 4)?;
    assert_eq!(d.bgra.as_ptr(), addr);
    drop(frames);
    for (picture, value) in [(a, 15), (c, 25), (d, 30)] {
        assert_eq!(&picture.bgra[..], &line(value));
    }
    Ok(())
}

#[test]
fn pipewire_crops_and_flips_padded_rgb() -> Result<()> {
    let mut pixels = [0; 17 * 56];
    for (i, row) in pixels.as_chunks_mut::<56>().0.iter_mut().enumerate() {
        for p in row[..51].as_chunks_mut::<3>().0 {
            p.copy_from_slice(&[i as u8, 48, 86]);
        }
    }
    let frame = Frames::default().copy(&pixels, 17, 17, -56, 2)?;
    assert_eq!(
        (frame.width, frame.height, frame.bgra.len()),
        (16, 16, 1024)
    );
    assert_eq!(&frame.bgra[..4], &[86, 48, 16, 255]);
    assert_eq!(&frame.bgra[1020..], &[86, 48, 1, 255]);
    Ok(())
}
