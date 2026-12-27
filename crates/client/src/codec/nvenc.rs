use super::*;
use std::{ffi::c_void, ptr};

unsafe extern "C" {
    fn rd_nv_open(w: u32, h: u32, fps: u32, rate: u32, status: *mut i32) -> *mut c_void;
    fn rd_nv_free(session: *mut c_void);
    fn rd_nv_rate(session: *mut c_void, rate: u32) -> i32;
    fn rd_nv_encode(
        session: *mut c_void,
        bgra: *const u8,
        key: i32,
        data: *mut *const u8,
        len: *mut u32,
    ) -> i32;
    fn rd_nv_unlock(session: *mut c_void) -> i32;
}

pub(super) struct Session {
    handle: *mut c_void,
    frame_bytes: usize,
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { rd_nv_free(self.handle) }
    }
}

impl Session {
    pub(super) fn open(w: u32, h: u32, fps: u32, rate: u32) -> Result<Self> {
        let frame_bytes = frame_len(w, h)?;
        ensure!(fps > 0, "invalid NVENC frame rate");
        let mut status = -1;
        let handle = unsafe { rd_nv_open(w, h, fps, rate, &mut status) };
        ensure!(!handle.is_null(), "NVENC unavailable ({status})");
        Ok(Self {
            handle,
            frame_bytes,
        })
    }

    pub(super) fn bitrate(&mut self, rate: u32) -> bool {
        unsafe { rd_nv_rate(self.handle, rate) == 0 }
    }

    pub(super) fn encode(&mut self, frame: Option<&Bytes>, key: bool) -> Result<Bytes> {
        // A null input reuses the previous screen in the driver's input buffer.
        let pixels = if let Some(frame) = frame {
            ensure!(
                frame.len() == self.frame_bytes,
                "invalid NVENC frame length"
            );
            frame.as_ptr()
        } else {
            ptr::null()
        };
        let (mut data, mut len) = (ptr::null(), 0u32);
        let status = unsafe { rd_nv_encode(self.handle, pixels, key.into(), &mut data, &mut len) };
        ensure!(status == 0, "NVENC encode failed ({status})");
        let valid = !data.is_null() && (1..=8 << 20).contains(&len);
        let packet = valid.then(|| {
            Bytes::copy_from_slice(unsafe { std::slice::from_raw_parts(data, len as usize) })
        });
        let status = unsafe { rd_nv_unlock(self.handle) };
        ensure!(status == 0, "NVENC bitstream unlock failed ({status})");
        packet.ok_or_else(|| anyhow::anyhow!("invalid NVENC packet size {len}"))
    }
}
