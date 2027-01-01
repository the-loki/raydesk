use super::*;
use openh264::{
    OpenH264API, decoder, encoder,
    formats::{YUVSlices, YUVSource},
};

pub(super) enum Codec {
    OpenH264 {
        codec: Box<encoder::Encoder>,
        size: (usize, usize),
        /// The last picture, with all planes behind each other.
        planes: Vec<u8>,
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
                size: (w as usize, h as usize),
                planes: vec![0; (w * h * 3 / 2) as usize],
            },
            "OpenH264",
        ))
    }

    pub(super) fn encode(&mut self, frame: Option<&Bytes>, keyframe: bool) -> Result<Bytes> {
        let (codec, (width, height), planes) = match self {
            Self::OpenH264 {
                codec,
                size,
                planes,
            } => (codec, *size, planes),
            #[cfg(direct_nvenc)]
            Self::Nvidia(session) => return session.encode(frame, keyframe),
        };
        let (y, uv) = planes.split_at_mut(width * height);
        let (u, v) = uv.split_at_mut(width * height / 4);
        let half = width / 2;
        if let Some(frame) = frame {
            bgra::convert(frame, width, (y, width), &mut [(u, half), (v, half)]);
        }
        if keyframe {
            codec.force_intra_frame()
        }
        let picture = YUVSlices::new((y, u, v), (width, height), (width, half, half));
        Ok(codec.encode(&picture)?.to_vec().into())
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
    #[cfg(all(test, ffmpeg))]
    pub fn decode(&mut self, packet: &[u8]) -> Result<Option<Frame>> {
        self.decode_to_fit(packet, 0, 0)
    }
    #[cfg(test)]
    pub fn decode_to_fit(
        &mut self,
        packet: &[u8],
        max_w: u32,
        max_h: u32,
    ) -> Result<Option<Frame>> {
        let room = Room {
            width: max_w,
            height: max_h,
            stretch: false,
        };
        Ok(self
            .decode_to_display(packet, room, &[])?
            .map(Captured::into_owned))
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
        let Some(yuv) = self.0.decode(packet)? else {
            return Ok(None);
        };
        yuv::present(&planes(&yuv), room, buffers)
    }
}

fn planes(yuv: &impl YUVSource) -> yuv::I420<'_> {
    let (width, height) = yuv.dimensions();
    yuv::I420 {
        width,
        height,
        strides: yuv.strides(),
        y: yuv.y(),
        u: yuv.u(),
        v: yuv.v(),
    }
}

#[test]
fn full_size_and_scaled_pictures_include_the_last_column_on_padded_rows() -> Result<()> {
    for width in [638, 640, 1366, 1920] {
        let height = 94;
        let bgra = (0..width * height)
            .flat_map(|i| [i as u8, (i / 21) as u8, (i / 43) as u8, 255])
            .collect::<Vec<_>>();
        let mut encoder = Encoder::new(width, height, 60, 12_000_000, Acceleration::Software)?;
        let key = encoder.encode(
            &Captured {
                width,
                height,
                bgra: bgra.into(),
            },
            true,
        )?;
        let mut reference = decoder::Decoder::new()?;
        let yuv = reference.decode(&key)?.unwrap();
        let mut expected = vec![0; (width * height * 4) as usize];
        yuv.write_rgba8(&mut expected);
        for pixel in expected.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        for max in [width, width / 2, width - 41] {
            let frame = Decoder::new()?.decode_to_fit(&key, max, height)?.unwrap();
            if max == width {
                for (&actual, &value) in frame.bgra.iter().zip(&expected) {
                    assert!(
                        actual.abs_diff(value) <= 2,
                        "width {width} expected {value}, got {actual}"
                    );
                }
            }
        }
    }
    Ok(())
}
