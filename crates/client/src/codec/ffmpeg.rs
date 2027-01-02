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
    fn rd_canvas(c: *mut c_void, out: *mut Planes) -> i32;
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
    fn rd_decode(c: *mut c_void, data: *const u8, len: i32, out: *mut Planes) -> i32;
    fn rd_video_free(c: *mut c_void);
}

// The layout of `Planes` in av.c.
#[repr(C)]
struct Planes {
    data: [*mut u8; 3],
    steps: [i32; 3],
    count: i32,
    width: i32,
    height: i32,
}

impl Planes {
    const NONE: Self = Self {
        data: [ptr::null_mut(); 3],
        steps: [0; 3],
        count: 0,
        width: 0,
        height: 0,
    };

    /// The start of a plane, its length and the bytes from one row to the next. All after the
    /// first have half as many rows.
    fn plane(&self, index: usize) -> (*mut u8, usize, usize) {
        let step = self.steps[index] as usize;
        let rows = self.height as usize >> usize::from(index > 0);
        (self.data[index], step * rows, step)
    }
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

/// The cards of this computer that can render.
pub(crate) fn render_nodes() -> Vec<std::path::PathBuf> {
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
            let chosen = std::env::var_os("RAYDESK_RENDER_NODE");
            for node in chosen.map_or_else(render_nodes, |path| vec![path.into()]) {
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
        if let Some(pixels) = frame {
            self.draw(pixels)?;
        }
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

    /// Converts a picture for the encoders that do not take BGRA.
    fn draw(&mut self, pixels: &[u8]) -> Result<()> {
        let mut canvas = Planes::NONE;
        let status = unsafe { rd_canvas(self.0, &mut canvas) };
        ensure!(status == 0, "no memory for the picture");
        // The planes belong to this encoder, do not overlap and stay until its next call.
        let plane = |index| {
            let (data, len, step) = canvas.plane(index);
            (unsafe { std::slice::from_raw_parts_mut(data, len) }, step)
        };
        let width = canvas.width as usize;
        match canvas.count {
            2 => bgra::convert(pixels, width, plane(0), &mut [plane(1)]),
            3 => bgra::convert(pixels, width, plane(0), &mut [plane(1), plane(2)]),
            _ => {}
        }
        Ok(())
    }

    pub(super) fn encode_card(&mut self, card: &Card, keyframe: bool) -> Result<Bytes> {
        ensure!(card.planes.len() <= PLANES, "unsupported picture layout");
        let mut buffers = CardBuffers {
            device: card.device.unwrap_or(0),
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
        room: Room,
        buffers: &[DisplayBuffer],
    ) -> Result<Option<Captured>> {
        ensure!(
            !packet.is_empty() && packet.len() <= 8 << 20,
            "invalid video packet length"
        );
        let mut picture = Planes::NONE;
        let len = packet.len() as i32;
        let status = unsafe { rd_decode(self.0.0, packet.as_ptr(), len, &mut picture) };
        ensure!(status >= 0, "invalid H.264 packet ({status})");
        if status == 0 {
            return Ok(None);
        }
        // The decoder keeps the planes until its next call.
        let plane = |index| {
            let (data, len, step) = picture.plane(index);
            (unsafe { std::slice::from_raw_parts(data, len) }, step)
        };
        let [(y, ys), (u, us), (v, vs)] = [plane(0), plane(1), plane(2)];
        let picture = yuv::I420 {
            width: picture.width as usize,
            height: picture.height as usize,
            strides: (ys, us, vs),
            y,
            u,
            v,
        };
        yuv::present(&picture, room, buffers)
    }
}
