use super::*;
use std::{
    ffi::{CString, c_char, c_int, c_void},
    os::fd::AsRawFd,
    ptr,
};

unsafe extern "C" {
    fn rd_encoder(
        w: u32,
        h: u32,
        fps: u32,
        bitrate: u32,
        backend: i32,
        va_device: *const c_char,
    ) -> *mut c_void;
    fn rd_bitrate(c: *mut c_void, bitrate: u32) -> i32;
    fn rd_encode(
        c: *mut c_void,
        pixels: *const u8,
        owner: *const c_void,
        retain: unsafe extern "C" fn(*const c_void) -> *mut c_void,
        release: unsafe extern "C" fn(*mut c_void, *mut u8),
        keyframe: i32,
        out: *mut *const u8,
    ) -> i32;
    fn rd_encode_card(
        c: *mut c_void,
        picture: *const CardBuffers,
        keyframe: i32,
        out: *mut *const u8,
    ) -> i32;
    fn rd_decoder() -> *mut c_void;
    fn rd_decode(
        c: *mut c_void,
        data: *const u8,
        len: i32,
        width: *mut u32,
        height: *mut u32,
    ) -> i32;
    fn rd_pixels(c: *mut c_void, out: *mut u8, width: u32, height: u32) -> i32;
    fn rd_video_free(c: *mut c_void);
}

const PLANES: usize = 4;

// The layout of `CardBuffers` in av.c.
#[repr(C)]
struct CardBuffers {
    device: u64,
    modifier: u64,
    width: u32,
    height: u32,
    count: u32,
    fds: [c_int; PLANES],
    offsets: [u32; PLANES],
    strides: [u32; PLANES],
}

// The borrowed owner is valid for the call. FFmpeg may keep the read-only
// frame longer, so give its buffer one independent reference to the pixels.
unsafe extern "C" fn retain(owner: *const c_void) -> *mut c_void {
    let bytes = unsafe { &*owner.cast::<Bytes>() };
    Box::into_raw(Box::new(bytes.clone())).cast()
}

unsafe extern "C" fn release(owner: *mut c_void, _: *mut u8) {
    unsafe { drop(Box::from_raw(owner.cast::<Bytes>())) }
}

pub(super) struct Codec(*mut c_void);

impl Drop for Codec {
    fn drop(&mut self) {
        unsafe { rd_video_free(self.0) }
    }
}

fn render_nodes() -> Vec<std::path::PathBuf> {
    if let Some(path) = std::env::var_os("RAYDESK_RENDER_NODE") {
        return vec![path.into()];
    }
    let mut nodes: Vec<_> = std::fs::read_dir("/dev/dri")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().as_encoded_bytes().starts_with(b"renderD"))
        .map(|entry| entry.path())
        .collect();
    nodes.sort_unstable();
    nodes
}

impl Codec {
    pub(super) fn open(
        w: u32,
        h: u32,
        fps: u32,
        bitrate: u32,
        acceleration: Acceleration,
        format: VideoFormat,
    ) -> Result<(Self, &'static str)> {
        if format == VideoFormat::Vp8 {
            let codec = unsafe { rd_encoder(w, h, fps, bitrate, 2, ptr::null()) };
            ensure!(!codec.is_null(), "libvpx unavailable");
            return Ok((Self(codec), "libvpx"));
        }
        if matches!(acceleration, Acceleration::Auto | Acceleration::Nvidia) {
            let gpu = unsafe { rd_encoder(w, h, fps, bitrate, 1, ptr::null()) };
            if !gpu.is_null() {
                return Ok((Self(gpu), "NVENC"));
            }
            ensure!(acceleration != Acceleration::Nvidia, "NVENC unavailable");
        }
        if acceleration != Acceleration::Software {
            for node in render_nodes() {
                let Some(node) = node.to_str().and_then(|path| CString::new(path).ok()) else {
                    continue;
                };
                let gpu = unsafe { rd_encoder(w, h, fps, bitrate, 0, node.as_ptr()) };
                if !gpu.is_null() {
                    return Ok((Self(gpu), "VA-API"));
                }
            }
            ensure!(acceleration != Acceleration::Vaapi, "VA-API unavailable");
        }
        let cpu = unsafe { rd_encoder(w, h, fps, bitrate, 0, ptr::null()) };
        ensure!(!cpu.is_null(), "libx264 unavailable");
        Ok((Self(cpu), "x264"))
    }

    pub(super) fn bitrate(&mut self, target: u32) -> bool {
        unsafe { rd_bitrate(self.0, target) == 1 }
    }

    pub(super) fn encode(&mut self, frame: Option<&Bytes>, keyframe: bool) -> Result<Bytes> {
        let mut out = ptr::null();
        let n = unsafe {
            rd_encode(
                self.0,
                frame.map_or(ptr::null(), |data| data.as_ptr()),
                frame.map_or(ptr::null(), |data| ptr::from_ref(data).cast()),
                retain,
                release,
                keyframe.into(),
                &mut out,
            )
        };
        packet(out, n)
    }

    pub(super) fn encode_card(&mut self, card: &Card, keyframe: bool) -> Result<Bytes> {
        ensure!(card.planes.len() <= PLANES, "unsupported picture layout");
        let mut buffers = CardBuffers {
            device: card.device,
            modifier: card.modifier,
            width: card.width,
            height: card.height,
            count: card.planes.len() as u32,
            fds: [-1; PLANES],
            offsets: [0; PLANES],
            strides: [0; PLANES],
        };
        for (i, plane) in card.planes.iter().enumerate() {
            buffers.fds[i] = plane.fd.as_raw_fd();
            buffers.offsets[i] = plane.offset;
            buffers.strides[i] = plane.stride;
        }
        let mut out = ptr::null();
        let n = unsafe { rd_encode_card(self.0, &buffers, keyframe.into(), &mut out) };
        packet(out, n)
    }
}

fn packet(data: *const u8, len: i32) -> Result<Bytes> {
    ensure!(len > 0 && !data.is_null(), "video encoder returned {len}");
    // The packet remains owned by the codec until its next call.
    Ok(Bytes::copy_from_slice(unsafe {
        std::slice::from_raw_parts(data, len as usize)
    }))
}

pub struct Decoder(Codec);

impl Decoder {
    pub fn new() -> Result<Self> {
        let ptr = unsafe { rd_decoder() };
        ensure!(!ptr.is_null(), "H.264 decoder unavailable");
        Ok(Self(Codec(ptr)))
    }

    pub fn decode_to_display(
        &mut self,
        packet: &[u8],
        max_w: u32,
        max_h: u32,
        buffers: &[DisplayBuffer],
    ) -> Result<Option<Captured>> {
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
        frame_len(width, height)?;
        let (width, height) = fit(width, height, max_w, max_h);
        display::convert((width, height), buffers, |bgra| {
            ensure!(
                unsafe { rd_pixels(self.0.0, bgra.as_mut_ptr(), width, height) } == height as i32,
                "failed to convert decoded frame"
            );
            Ok(())
        })
    }
}
