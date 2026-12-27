use super::*;
use std::{ffi::c_void, ptr};

unsafe extern "C" {
    fn rd_nvdec_open() -> *mut c_void;
    fn rd_nvdec_free(handle: *mut c_void);
    fn rd_nvdec_frame(
        handle: *mut c_void,
        data: *const u8,
        len: u32,
        nv12: *mut *const u8,
        width: *mut u32,
        height: *mut u32,
    ) -> i32;
}

pub(super) struct Session {
    handle: *mut c_void,
    chroma: Vec<u8>,
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { rd_nvdec_free(self.handle) };
    }
}

impl Session {
    pub(super) fn open() -> Result<Self> {
        let handle = unsafe { rd_nvdec_open() };
        ensure!(!handle.is_null(), "NVDEC unavailable");
        Ok(Self {
            handle,
            chroma: Vec::new(),
        })
    }

    pub(super) fn decode_to_display(
        &mut self,
        packet: &[u8],
        max_w: u32,
        max_h: u32,
        buffers: &[DisplayBuffer],
    ) -> Result<Option<Captured>> {
        let (mut pixels, mut w, mut h) = (ptr::null(), 0, 0);
        let status = unsafe {
            rd_nvdec_frame(
                self.handle,
                packet.as_ptr(),
                packet.len() as u32,
                &mut pixels,
                &mut w,
                &mut h,
            )
        };
        ensure!(
            status == 0 && !pixels.is_null(),
            "NVDEC failed to return a complete picture"
        );
        let samples = frame_len(w, h)? / 4;
        // The driver wrapper owns a tightly packed NV12 picture until the next call.
        let frame = unsafe { std::slice::from_raw_parts(pixels, samples * 3 / 2) };
        let (y, uv) = frame.split_at(samples);
        self.chroma.resize(samples / 2, 0);
        let (u, v) = self.chroma.split_at_mut(samples / 4);
        for ((a, b), &[cb, cr]) in u.iter_mut().zip(v.iter_mut()).zip(uv.as_chunks::<2>().0) {
            *a = cb;
            *b = cr;
        }
        let width = w as usize;
        yuv::present(
            &yuv::I420 {
                width,
                height: h as usize,
                strides: (width, width / 2, width / 2),
                y,
                u,
                v,
            },
            max_w,
            max_h,
            buffers,
        )
    }
}
