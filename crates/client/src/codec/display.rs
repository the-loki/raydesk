use super::*;
use memmap2::MmapMut;
use std::sync::{Arc, Mutex};

impl Captured {
    pub(super) fn into_owned(self) -> Frame {
        Frame {
            width: self.width,
            height: self.height,
            bgra: self.bgra.into(),
        }
    }
}

pub(super) fn convert(
    (width, height): (u32, u32),
    buffers: &[DisplayBuffer],
    fill: impl Fn(&mut [u8]) -> Result<()>,
) -> Result<Option<Captured>> {
    let len = frame_len(width, height)?;
    for target in buffers {
        if target.byte_len() == len
            && let Some(bgra) = target.write(&fill)?
        {
            return Ok(Some(Frame {
                width,
                height,
                bgra,
            }));
        }
    }
    let mut bgra = vec![0; len + DisplayBuffer::PADDING];
    fill(&mut bgra)?;
    bgra.truncate(len);
    Ok(Some(Frame {
        width,
        height,
        bgra: bgra.into(),
    }))
}

// A decoder and a presenter can both request the next free mapping.
// A published image keeps it read-only until all readers let go.
#[derive(Clone)]
pub struct DisplayBuffer {
    map: Arc<Mutex<Option<Arc<MmapMut>>>>,
    address: usize,
    len: usize,
}

struct Published(Arc<MmapMut>);

impl AsRef<[u8]> for Published {
    fn as_ref(&self) -> &[u8] {
        &self.0[..self.0.len() - DisplayBuffer::PADDING]
    }
}

impl DisplayBuffer {
    // Space for a SIMD store at the right edge of the final scanline.
    pub const PADDING: usize = 64;

    pub fn new(map: MmapMut) -> Self {
        assert!(map.len() > Self::PADDING);
        Self {
            address: map.as_ptr() as usize,
            len: map.len() - Self::PADDING,
            map: Arc::new(Mutex::new(Some(Arc::new(map)))),
        }
    }

    pub fn contains(&self, pixels: &[u8]) -> bool {
        pixels.len() == self.len && pixels.as_ptr() as usize == self.address
    }

    pub fn byte_len(&self) -> usize {
        self.len
    }

    /// Prevent stale decoder handles from writing after the presenter stops
    /// tracking releases. Existing read-only images retain their mapping.
    pub fn retire(&self) {
        self.map.lock().unwrap().take();
    }

    /// The writable slice includes padding. Readers see just the pixels.
    pub fn write(&self, fill: impl FnOnce(&mut [u8]) -> Result<()>) -> Result<Option<Bytes>> {
        let Ok(mut owner) = self.map.try_lock() else {
            return Ok(None);
        };
        let Some(owner) = owner.as_mut() else {
            return Ok(None);
        };
        let Some(pixels) = Arc::get_mut(owner) else {
            return Ok(None);
        };
        fill(pixels)?;
        Ok(Some(Bytes::from_owner(Published(owner.clone()))))
    }
}
