use crate::codec::{Captured, frame_len};
use anyhow::{Result, ensure};
use std::{
    ffi::c_void,
    os::fd::{IntoRawFd, OwnedFd},
    ptr::{self, NonNull},
    time::Duration,
};

unsafe extern "C" {
    fn rd_pw_open(fd: i32, node: u32, fps: u32) -> *mut c_void;
    fn rd_pw_acquire(
        p: *mut c_void,
        wait_ns: i64,
        data: *mut *const u8,
        w: *mut u32,
        h: *mut u32,
        stride: *mut i32,
    ) -> i32;
    fn rd_pw_release(p: *mut c_void);
    fn rd_pw_take_overwritten(p: *mut c_void) -> u32;
    fn rd_pw_close(p: *mut c_void);
}

pub(super) struct Stream(NonNull<c_void>);

// The PipeWire thread loop owns its callbacks. Its mutex protects the one
// outstanding buffer and we move the unique handle only between reads.
unsafe impl Send for Stream {}

impl Drop for Stream {
    fn drop(&mut self) {
        unsafe { rd_pw_close(self.0.as_ptr()) }
    }
}

struct Borrowed<'a>(&'a mut Stream);
impl Drop for Borrowed<'_> {
    fn drop(&mut self) {
        unsafe { rd_pw_release(self.0.0.as_ptr()) }
    }
}

impl Stream {
    pub fn take_overwritten(&mut self) -> u32 {
        unsafe { rd_pw_take_overwritten(self.0.as_ptr()) }
    }
    pub fn open(fd: OwnedFd, node: u32, fps: u32) -> Result<Self> {
        let stream = unsafe { rd_pw_open(fd.into_raw_fd(), node, fps) };
        Ok(Self(NonNull::new(stream).ok_or_else(|| {
            anyhow::anyhow!("无法打开 PipeWire 桌面流")
        })?))
    }
    pub fn read(&mut self, wait: Duration) -> Result<Option<Captured>> {
        let mut data = ptr::null();
        let (mut w, mut h, mut stride) = (0, 0, 0);
        let wait_ns = wait.as_nanos().min(i64::MAX as u128) as i64;
        let format = unsafe {
            rd_pw_acquire(
                self.0.as_ptr(),
                wait_ns,
                &mut data,
                &mut w,
                &mut h,
                &mut stride,
            )
        };
        if format == 0 {
            return Ok(None);
        }
        ensure!(format > 0, "PipeWire 已停止或像素格式不兼容");
        let _buffer = Borrowed(self);
        let (width, height) = (w & !1, h & !1);
        let mut bgra = Vec::with_capacity(frame_len(width, height)?);
        let step = stride.unsigned_abs() as usize;
        // The native side checks the full extent and holds the loop lock until release.
        let pixels = unsafe { std::slice::from_raw_parts(data, step * h as usize) };
        for row in 0..height {
            let y = if stride < 0 { h - 1 - row } else { row } as usize;
            let line = &pixels[y * step..(y + 1) * step];
            if format >= 4 {
                bgra.extend_from_slice(&line[..width as usize * 4])
            } else {
                for p in line.as_chunks::<3>().0.iter().take(width as usize) {
                    bgra.extend_from_slice(&[p[0], p[1], p[2], 255]);
                }
            }
        }
        if matches!(format, 2 | 5) {
            for p in bgra.as_chunks_mut::<4>().0 {
                p.swap(0, 2)
            }
        }
        Ok(Some(Captured {
            width,
            height,
            bgra: bgra.into(),
        }))
    }
}
