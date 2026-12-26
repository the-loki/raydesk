use super::*;
use openh264::{
    OpenH264API, decoder, encoder,
    formats::{BgraSliceU8, YUVBuffer, YUVSource},
};

pub(super) struct Codec {
    codec: encoder::Encoder,
    yuv: YUVBuffer,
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
        let codec = encoder::Encoder::with_api_config(OpenH264API::from_source(), config)?;
        Ok((
            Self {
                codec,
                yuv: YUVBuffer::new(w as usize, h as usize),
            },
            "OpenH264",
        ))
    }

    pub(super) fn encode(&mut self, frame: Option<&Bytes>, keyframe: bool) -> Result<Bytes> {
        if let Some(frame) = frame {
            self.yuv
                .read_bgra8(BgraSliceU8::new(frame, self.yuv.dimensions()));
        }
        if keyframe {
            self.codec.force_intra_frame()
        }
        Ok(self.codec.encode(&self.yuv)?.to_vec().into())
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
        ensure!(
            !packet.is_empty() && packet.len() <= 8 << 20,
            "invalid video packet length"
        );
        let Some(yuv) = self.0.decode(packet)? else {
            return Ok(None);
        };
        let (width, height) = yuv.dimensions();
        let (width, height) = (width as u32, height as u32);
        let len = frame_len(width, height)?;
        let target = fit(width, height, max_w, max_h);
        if (target.0 * 2, target.1 * 2) == (width, height) {
            return Ok(Some(half(&yuv, target)));
        }
        let mut bgra = vec![0; len];
        yuv.write_rgba8(&mut bgra);
        if target != (width, height) {
            let source = image::RgbaImage::from_raw(width, height, bgra).unwrap();
            bgra = image::imageops::thumbnail(&source, target.0, target.1).into_raw();
        }
        let (width, height) = target;
        for p in bgra.as_chunks_mut::<4>().0.iter_mut() {
            p.swap(0, 2)
        }
        Ok(Some(Frame {
            width,
            height,
            bgra,
        }))
    }
}

// An I420 chroma pair already covers exactly one output pixel at half size.
// Average its four luma samples before the limited-range BT.601 conversion.
fn half(yuv: &impl YUVSource, (width, height): (u32, u32)) -> Frame {
    let (ys, us, vs) = yuv.strides();
    let w = width as usize;
    let mut bgra = vec![0; w * height as usize * 4];
    let channel = |value: i32| ((value + 128) >> 8).clamp(0, 255) as u8;
    for (row, out) in bgra.chunks_exact_mut(w * 4).enumerate() {
        let offset = 2 * row * ys;
        let top = yuv.y()[offset..offset + 2 * w].as_chunks::<2>().0;
        let bottom = yuv.y()[offset + ys..offset + ys + 2 * w].as_chunks::<2>().0;
        let us = &yuv.u()[row * us..row * us + w];
        let vs = &yuv.v()[row * vs..row * vs + w];
        for (x, pixel) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let [a, b] = top[x].map(i32::from);
            let [c, d] = bottom[x].map(i32::from);
            let y = 298 * (((a + b + c + d + 2) >> 2) - 16);
            let u = i32::from(us[x]) - 128;
            let v = i32::from(vs[x]) - 128;
            *pixel = [
                channel(y + 516 * u),
                channel(y - 100 * u - 208 * v),
                channel(y + 409 * v),
                255,
            ];
        }
    }
    Frame {
        width,
        height,
        bgra,
    }
}
