use anyhow::{Result, ensure};
use bytes::Bytes;

#[cfg(ffmpeg)]
mod ffmpeg;
#[cfg(ffmpeg)]
use ffmpeg as platform;
#[cfg(any(not(ffmpeg), test))]
mod portable;
#[cfg(not(ffmpeg))]
use portable as platform;

pub use platform::Decoder;

#[cfg(all(test, ffmpeg))]
mod interop;

#[derive(PartialEq)]
pub struct Frame<B = Vec<u8>> {
    pub width: u32,
    pub height: u32,
    pub bgra: B,
}

pub type Captured = Frame<Bytes>;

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

fn fit(width: u32, height: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let scale = (max_w as f64 / width as f64).min(max_h as f64 / height as f64);
    if scale < 1. && scale * width.min(height) as f64 >= 16. {
        (
            (width as f64 * scale).round() as u32,
            (height as f64 * scale).round() as u32,
        )
    } else {
        (width, height)
    }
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

    pub fn refresh(&mut self, keyframe: bool) -> Result<Bytes> {
        ensure!(self.has_picture, "no previous screen");
        self.inner.encode(None, keyframe)
    }

    pub(crate) fn bitrate(&mut self, target: u32) -> bool {
        #[cfg(ffmpeg)]
        return self.inner.bitrate(target);
        #[cfg(not(ffmpeg))]
        {
            let _ = target;
            false
        }
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}
