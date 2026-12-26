use super::*;
use std::{ffi::c_void, ptr};

unsafe extern "C" {
    fn rd_encoder(w: u32, h: u32, fps: u32, bitrate: u32, gpu: i32) -> *mut c_void;
    fn rd_encode(c: *mut c_void, pixels: *const u8, keyframe: i32, out: *mut *const u8) -> i32;
    fn rd_decoder() -> *mut c_void;
    fn rd_decode(
        c: *mut c_void,
        data: *const u8,
        len: i32,
        width: *mut u32,
        height: *mut u32,
    ) -> i32;
    fn rd_pixels(c: *mut c_void, out: *mut u8) -> i32;
    fn rd_video_free(c: *mut c_void);
}

pub(super) struct Codec(*mut c_void);

impl Drop for Codec {
    fn drop(&mut self) {
        unsafe { rd_video_free(self.0) }
    }
}

impl Codec {
    pub(super) fn open(
        w: u32,
        h: u32,
        fps: u32,
        bitrate: u32,
        acceleration: Acceleration,
    ) -> Result<(Self, &'static str)> {
        if acceleration != Acceleration::Software {
            let gpu = unsafe { rd_encoder(w, h, fps, bitrate, 1) };
            if !gpu.is_null() {
                return Ok((Self(gpu), "NVENC"));
            }
            ensure!(acceleration != Acceleration::Nvidia, "NVENC unavailable");
        }
        let cpu = unsafe { rd_encoder(w, h, fps, bitrate, 0) };
        ensure!(!cpu.is_null(), "libx264 unavailable");
        Ok((Self(cpu), "x264"))
    }

    pub(super) fn encode(&mut self, frame: Option<&Frame>, keyframe: bool) -> Result<Bytes> {
        let mut out = ptr::null();
        let n = unsafe {
            rd_encode(
                self.0,
                frame.map_or(ptr::null(), |f| f.bgra.as_ptr()),
                keyframe.into(),
                &mut out,
            )
        };
        ensure!(n > 0 && !out.is_null(), "H.264 encoder returned {n}");
        // The packet remains owned by the codec until its next call.
        Ok(Bytes::copy_from_slice(unsafe {
            std::slice::from_raw_parts(out, n as usize)
        }))
    }
}

pub struct Decoder(Codec);

impl Decoder {
    pub fn new() -> Result<Self> {
        let ptr = unsafe { rd_decoder() };
        ensure!(!ptr.is_null(), "H.264 decoder unavailable");
        Ok(Self(Codec(ptr)))
    }

    pub fn decode(&mut self, packet: &[u8]) -> Result<Option<Frame>> {
        ensure!(
            !packet.is_empty() && packet.len() <= 8 << 20,
            "invalid video packet length"
        );
        let (mut width, mut height) = (0, 0);
        let status = unsafe {
            rd_decode(
                self.0.0,
                packet.as_ptr(),
                packet.len() as i32,
                &mut width,
                &mut height,
            )
        };
        ensure!(status >= 0, "invalid H.264 packet ({status})");
        if status == 0 {
            return Ok(None);
        }
        let len = frame_len(width, height)?;
        // Allow SIMD stores at the right edge of the last scanline.
        let mut bgra = vec![0; len + 64];
        ensure!(
            unsafe { rd_pixels(self.0.0, bgra.as_mut_ptr()) } == height as i32,
            "failed to convert decoded frame"
        );
        bgra.truncate(len);
        Ok(Some(Frame {
            width,
            height,
            bgra,
        }))
    }
}
