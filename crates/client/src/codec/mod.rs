use anyhow::{Result, ensure};
use bytes::Bytes;

#[cfg(ffmpeg)]
mod ffmpeg;
#[cfg(ffmpeg)]
use ffmpeg as platform;
#[cfg(direct_nvenc)]
mod nvenc;
#[cfg(any(not(ffmpeg), test))]
mod portable;
#[cfg(not(ffmpeg))]
use portable as platform;

#[cfg(nvdec)]
mod nvdec;
#[cfg(any(nvdec, not(ffmpeg), test))]
mod yuv;

mod decoder;
pub use decoder::Decoder;

mod picture;
#[cfg(ffmpeg)]
pub(crate) use ffmpeg::render_nodes;
#[cfg(ffmpeg)]
pub use picture::Plane;
pub use picture::{Card, Picture};

#[cfg(all(test, any(ffmpeg, direct_nvenc)))]
mod interop;

#[derive(PartialEq)]
pub struct Frame<B = Vec<u8>> {
    pub width: u32,
    pub height: u32,
    pub bgra: B,
}

pub type Captured = Frame<Bytes>;

mod display;
pub use display::DisplayBuffer;

mod bgra;
mod resample;
mod scale;
pub use scale::double;
pub(crate) mod simd;
#[cfg(test)]
mod speed;
pub(crate) use scale::{half, with_lines};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Acceleration {
    Auto,
    Software,
    Nvidia,
    #[cfg(ffmpeg)]
    Vaapi,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum VideoFormat {
    H264,
    #[cfg(ffmpeg)]
    Vp8,
}

impl VideoFormat {
    pub fn name(self) -> &'static str {
        match self {
            Self::H264 => "H.264",
            #[cfg(ffmpeg)]
            Self::Vp8 => "VP8",
        }
    }
}

pub struct Encoder {
    width: u32,
    height: u32,
    inner: platform::Codec,
    has_picture: bool,
    pub backend: &'static str,
}

pub fn frame_len(width: u32, height: u32) -> Result<usize> {
    ensure!(
        (16..=8192).contains(&width)
            && (16..=8192).contains(&height)
            && u64::from(width) * u64::from(height) <= 4096 * 2304,
        "unsupported frame dimensions {width}x{height}"
    );
    Ok((width * height * 4) as usize)
}

/// Where a decoded picture will show. Larger ones are made smaller right away.
#[derive(Clone, Copy, Default)]
pub struct Room {
    pub width: u32,
    pub height: u32,
    /// Fill it, even if that changes the shape of the picture.
    pub stretch: bool,
}

impl Room {
    /// The size for a picture. It never grows, as the display does that with less effort.
    #[allow(dead_code)]
    fn fit(self, width: u32, height: u32) -> (u32, u32) {
        if self.stretch && self.width.min(self.height) >= 16 {
            return (width.min(self.width), height.min(self.height));
        }
        let scale = (self.width as f64 / width as f64).min(self.height as f64 / height as f64);
        if scale < 1. && scale * width.min(height) as f64 >= 16. {
            (
                (width as f64 * scale).round() as u32,
                (height as f64 * scale).round() as u32,
            )
        } else {
            (width, height)
        }
    }
}

#[test]
fn a_picture_keeps_its_shape_unless_it_is_stretched_and_never_grows() {
    let room = |width, height, stretch| Room {
        width,
        height,
        stretch,
    };
    assert_eq!(room(1000, 1000, false).fit(2000, 1000), (1000, 500));
    assert_eq!(room(1000, 1000, true).fit(2000, 800), (1000, 800));
    assert_eq!(room(4000, 4000, false).fit(2000, 1000), (2000, 1000));
    assert_eq!(room(0, 0, true).fit(2000, 1000), (2000, 1000));
}

impl Encoder {
    pub(crate) fn reopen(
        slot: &mut Option<Self>,
        (width, height): (u32, u32),
        fps: u32,
        bitrate: u32,
        acceleration: Acceleration,
        format: VideoFormat,
    ) -> Result<&mut Self> {
        // Closing a previous session after opening the next one can bring
        // down the NVENC worker while it is still processing the new input.
        drop(slot.take());
        Ok(slot.insert(Self::with_format(
            width,
            height,
            fps,
            bitrate,
            acceleration,
            format,
        )?))
    }

    pub fn new(
        width: u32,
        height: u32,
        fps: u32,
        bitrate: u32,
        acceleration: Acceleration,
    ) -> Result<Self> {
        Self::with_format(width, height, fps, bitrate, acceleration, VideoFormat::H264)
    }

    pub(crate) fn with_format(
        width: u32,
        height: u32,
        fps: u32,
        bitrate: u32,
        acceleration: Acceleration,
        format: VideoFormat,
    ) -> Result<Self> {
        frame_len(width, height)?;
        ensure!(
            width.is_multiple_of(2)
                && height.is_multiple_of(2)
                && (1..=120).contains(&fps)
                && (100_000..=100_000_000).contains(&bitrate),
            "invalid encoder settings"
        );
        let (inner, backend) =
            platform::Codec::open(width, height, fps, bitrate, acceleration, format)?;
        Ok(Self {
            width,
            height,
            inner,
            has_picture: false,
            backend,
        })
    }

    pub fn encode(&mut self, frame: &Captured, keyframe: bool) -> Result<Bytes> {
        ensure!(
            frame.width == self.width
                && frame.height == self.height
                && frame.bgra.len() == frame_len(self.width, self.height)?,
            "frame does not match encoder"
        );
        let bytes = self.inner.encode(Some(&frame.bgra), keyframe)?;
        self.has_picture = true;
        Ok(bytes)
    }

    pub fn encode_picture(&mut self, picture: &Picture, keyframe: bool) -> Result<Bytes> {
        match picture {
            Picture::Memory(frame) => self.encode(frame, keyframe),
            #[cfg(ffmpeg)]
            Picture::Card { card, .. } => {
                ensure!(
                    picture.size() == self.size(),
                    "picture does not match encoder"
                );
                let bytes = self.inner.encode_card(card, keyframe)?;
                self.has_picture = true;
                Ok(bytes)
            }
            #[cfg(not(ffmpeg))]
            Picture::Card { card, .. } => match **card {},
        }
    }

    pub fn refresh(&mut self, keyframe: bool) -> Result<Bytes> {
        ensure!(self.has_picture, "no previous screen");
        self.inner.encode(None, keyframe)
    }

    pub(crate) fn bitrate(&mut self, target: u32) -> bool {
        self.inner.bitrate(target)
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Whether it may take pictures that stay on the graphics card.
    pub(crate) fn reads_card(&self) -> bool {
        self.backend == "VA-API"
    }
}
