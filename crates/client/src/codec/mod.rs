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

impl Captured {
    pub(crate) fn half(&self) -> Self {
        let width = (self.width / 2) & !1;
        let height = (self.height / 2) & !1;
        if (width * 2, height * 2) == (self.width, self.height) {
            // Exact 2:1 scaling has a fixed box for every pixel. The four
            // channels are independent and can be averaged in parallel.
            let stride = self.width as usize * 4;
            let mut bgra = vec![0; (width * height * 4) as usize];
            for (rows, dst) in self
                .bgra
                .chunks_exact(stride * 2)
                .zip(bgra.chunks_exact_mut(stride / 2))
            {
                let (top, bottom) = rows.split_at(stride);
                let pairs = top.as_chunks::<8>().0.iter().zip(bottom.as_chunks::<8>().0);
                for ((a, b), pixel) in pairs.zip(dst.as_chunks_mut::<4>().0) {
                    for c in 0..4 {
                        let sum = a[c] as u16 + a[c + 4] as u16 + b[c] as u16 + b[c + 4] as u16;
                        pixel[c] = ((sum + 2) / 4) as u8;
                    }
                }
            }
            return Self {
                width,
                height,
                bgra: bgra.into(),
            };
        }
        let view = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
            self.width,
            self.height,
            self.bgra.as_ref(),
        )
        .expect("complete screen buffer");
        let pixels = image::imageops::thumbnail(&view, width, height);
        Self {
            width,
            height,
            bgra: pixels.into_raw().into(),
        }
    }
}

#[test]
fn reduced_capture_averages_pixels_and_keeps_both_edges_on_even_screens() {
    for (width, height) in [(960, 540), (1366, 768), (1920, 1080)] {
        let mut bytes = [30, 42, 72, 255].repeat(width * height);
        bytes[0] = 230;
        let last = bytes.len() - 2;
        bytes[last] = 232;
        let small = Captured {
            width: width as u32,
            height: height as u32,
            bgra: bytes.into(),
        }
        .half();
        assert_eq!(small.width as usize, (width / 2) & !1);
        assert_eq!(small.height as usize, (height / 2) & !1);
        assert_eq!(small.bgra.len(), (small.width * small.height * 4) as usize);
        assert!(small.bgra[0] > 30 && small.bgra[0] <= 80);
        assert!(small.bgra[small.bgra.len() - 2] > 72);
        assert_eq!(&small.bgra[100..104], &[30, 42, 72, 255]);
    }
}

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
}
