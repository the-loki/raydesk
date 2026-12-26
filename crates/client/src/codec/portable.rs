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
        let mut bgra = vec![0; frame_len(width, height)?];
        yuv.write_rgba8(&mut bgra);
        let target = fit(width, height, max_w, max_h);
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
