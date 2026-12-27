use super::*;
use openh264::{
    OpenH264API, decoder, encoder,
    formats::{BgraSliceU8, YUVBuffer, YUVSource},
};

pub(super) enum Codec {
    OpenH264 {
        codec: Box<encoder::Encoder>,
        yuv: YUVBuffer,
    },
    #[cfg(direct_nvenc)]
    Nvidia(nvenc::Session),
}

impl Codec {
    pub(super) fn open(
        w: u32,
        h: u32,
        fps: u32,
        bitrate: u32,
        acceleration: Acceleration,
        _: VideoFormat,
    ) -> Result<(Self, &'static str)> {
        use encoder::{
            BitRate, Complexity, EncoderConfig, FrameRate, IntraFramePeriod, Profile,
            RateControlMode, UsageType,
        };
        #[cfg(direct_nvenc)]
        if acceleration != Acceleration::Software {
            match nvenc::Session::open(w, h, fps, bitrate) {
                Ok(session) => return Ok((Self::Nvidia(session), "NVENC")),
                Err(e) if acceleration == Acceleration::Nvidia => return Err(e),
                Err(_) => {}
            }
        }
        #[cfg(not(direct_nvenc))]
        ensure!(
            acceleration != Acceleration::Nvidia,
            "NVENC unavailable on this build"
        );
        let config = EncoderConfig::new()
            .usage_type(UsageType::ScreenContentRealTime)
            .profile(Profile::Baseline)
            .bitrate(BitRate::from_bps(bitrate))
            .max_frame_rate(FrameRate::from_hz(fps as f32))
            .intra_frame_period(IntraFramePeriod::auto())
            .complexity(Complexity::Low)
            .rate_control_mode(RateControlMode::Bitrate)
            .background_detection(false)
            .adaptive_quantization(false)
            .skip_frames(true);
        // Limit the memory and bitrate overhead of parallel slices to busy streams.
        let limit = if bitrate < 2_000_000 || w * h < 1920 * 1080 {
            1
        } else if w * h >= 2560 * 1440 || fps > 60 {
            4
        } else if fps > 30 {
            2
        } else {
            1
        };
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(limit));
        let config = if threads > 1 {
            config.num_threads(threads as u16).max_slice_len(64 * 1024)
        } else {
            config
        };
        let codec = encoder::Encoder::with_api_config(OpenH264API::from_source(), config)?;
        Ok((
            Self::OpenH264 {
                codec: Box::new(codec),
                yuv: YUVBuffer::new(w as usize, h as usize),
            },
            "OpenH264",
        ))
    }

    pub(super) fn encode(&mut self, frame: Option<&Bytes>, keyframe: bool) -> Result<Bytes> {
        let (codec, yuv) = match self {
            Self::OpenH264 { codec, yuv } => (codec, yuv),
            #[cfg(direct_nvenc)]
            Self::Nvidia(session) => return session.encode(frame, keyframe),
        };
        if let Some(frame) = frame {
            yuv.read_bgra8(BgraSliceU8::new(frame, yuv.dimensions()));
        }
        if keyframe {
            codec.force_intra_frame()
        }
        Ok(codec.encode(yuv)?.to_vec().into())
    }

    #[cfg(not(ffmpeg))]
    pub(super) fn bitrate(&mut self, _target: u32) -> bool {
        match self {
            Self::OpenH264 { .. } => false,
            #[cfg(direct_nvenc)]
            Self::Nvidia(session) => session.bitrate(_target),
        }
    }
}

pub struct Decoder(decoder::Decoder);
impl Decoder {
    pub fn new() -> Result<Self> {
        Ok(Self(decoder::Decoder::new()?))
    }
    pub fn decode(&mut self, packet: &[u8]) -> Result<Option<Frame>> {
        self.decode_to_fit(packet, 0, 0)
    }
    pub fn decode_to_fit(
        &mut self,
        packet: &[u8],
        max_w: u32,
        max_h: u32,
    ) -> Result<Option<Frame>> {
        Ok(self
            .decode_to_display(packet, max_w, max_h, &[])?
            .map(Captured::into_owned))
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
        let Some(yuv) = self.0.decode(packet)? else {
            return Ok(None);
        };
        let (width, height) = yuv.dimensions();
        let (width, height) = (width as u32, height as u32);
        frame_len(width, height)?;
        let target = fit(width, height, max_w, max_h);
        display::convert(target, buffers, |out| {
            let bgra = &mut out[..(target.0 * target.1 * 4) as usize];
            if (target.0 * 2, target.1 * 2) == (width, height) {
                half(&yuv, target.0, bgra);
            } else if target != (width, height) {
                resize(&yuv, target, bgra);
            } else {
                yuv.write_rgba8(bgra);
                for p in bgra.as_chunks_mut::<4>().0.iter_mut() {
                    p.swap(0, 2)
                }
            }
            Ok(())
        })
    }
}

// An I420 chroma pair already covers exactly one output pixel at half size.
// Average its four luma samples before the limited-range BT.601 conversion.
fn half(yuv: &impl YUVSource, width: u32, bgra: &mut [u8]) {
    let (ys, us, vs) = yuv.strides();
    let w = width as usize;
    for (row, out) in bgra.chunks_exact_mut(w * 4).enumerate() {
        let offset = 2 * row * ys;
        let top = yuv.y()[offset..offset + 2 * w].as_chunks::<2>().0;
        let bottom = yuv.y()[offset + ys..offset + ys + 2 * w].as_chunks::<2>().0;
        let us = &yuv.u()[row * us..row * us + w];
        let vs = &yuv.v()[row * vs..row * vs + w];
        for (x, pixel) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let [a, b] = top[x].map(i32::from);
            let [c, d] = bottom[x].map(i32::from);
            *pixel = color(((a + b + c + d + 2) >> 2) as u8, us[x], vs[x]);
        }
    }
}

fn color(y: u8, u: u8, v: u8) -> [u8; 4] {
    let y = 298 * (i32::from(y) - 16);
    let u = i32::from(u) - 128;
    let v = i32::from(v) - 128;
    let channel = |value: i32| ((value + 128) >> 8).clamp(0, 255) as u8;
    [
        channel(y + 516 * u),
        channel(y - 100 * u - 208 * v),
        channel(y + 409 * v),
        255,
    ]
}

// Filter each plane at its native resolution before expanding to BGRA.
fn resize(yuv: &impl YUVSource, (width, height): (u32, u32), bgra: &mut [u8]) {
    let (w, h) = yuv.dimensions();
    let (ys, us, vs) = yuv.strides();
    let y = plane(yuv.y(), ys, w, h, width, height);
    let u = plane(yuv.u(), us, w / 2, h / 2, width, height);
    let v = plane(yuv.v(), vs, w / 2, h / 2, width, height);
    for (((pixel, y), u), v) in bgra.as_chunks_mut::<4>().0.iter_mut().zip(y).zip(u).zip(v) {
        *pixel = color(y, u, v);
    }
}

// Work in units of 1/output source pixels. Only the two ends
// of each box can have fractional coverage.
fn boxes(input: usize, output: u32) -> impl Iterator<Item = (usize, usize, u32, u32)> {
    (0..output).map(move |i| {
        let start = i * input as u32;
        let end = start + input as u32;
        let lo = start / output;
        let hi = (end - 1) / output;
        let a = end.min((lo + 1) * output) - start;
        let b = if hi == lo { 0 } else { end - hi * output };
        (lo as usize, hi as usize, a, b)
    })
}

fn plane(src: &[u8], stride: usize, w: usize, h: usize, width: u32, height: u32) -> Vec<u8> {
    let cols = boxes(w, width).collect::<Vec<_>>();
    let mut band = vec![0u32; w];
    let mut output = Vec::with_capacity((width * height) as usize);
    // Each sample covers w*h units. The frame size limit keeps the weighted
    // sum in u32, and leaves 56 fractional bits for a shared reciprocal.
    let reciprocal = (1u64 << 56).div_ceil((w * h) as u64);
    for (top, bottom, a, b) in boxes(h, height) {
        let row = |y: usize| &src[y * stride..y * stride + w];
        for ((value, t), bot) in band.iter_mut().zip(row(top)).zip(row(bottom)) {
            *value = a * u32::from(*t) + b * u32::from(*bot);
        }
        for y in top + 1..bottom {
            for (value, p) in band.iter_mut().zip(row(y)) {
                *value += height * u32::from(*p);
            }
        }
        for &(left, right, c, d) in &cols {
            let mut sum = band[left] * c + band[right] * d;
            if right > left + 1 {
                sum += band[left + 1..right].iter().sum::<u32>() * width;
            }
            output.push(((u64::from(sum) * reciprocal + (1 << 55)) >> 56) as u8);
        }
    }
    output
}
