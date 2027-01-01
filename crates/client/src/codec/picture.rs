use super::Captured;
use std::sync::Arc;

/// One buffer of a [`Card`] picture, shared between processes by its descriptor.
#[cfg(ffmpeg)]
pub struct Plane {
    pub fd: std::os::fd::OwnedFd,
    pub offset: u32,
    pub stride: u32,
}

/// A BGRX picture in the memory of a graphics card.
#[cfg(ffmpeg)]
pub struct Card {
    pub width: u32,
    pub height: u32,
    /// The number of the device node. Another card cannot read the layout.
    pub device: u64,
    pub modifier: u64,
    pub planes: Vec<Plane>,
}

/// Nothing encodes pictures on the card here, so there are none.
#[cfg(not(ffmpeg))]
pub enum Card {}

/// A captured screen, in main memory or still on the graphics card.
pub enum Picture {
    Memory(Captured),
    /// To be encoded in this size. Its content changes with the next capture.
    Card {
        width: u32,
        height: u32,
        card: Arc<Card>,
    },
}

impl From<Captured> for Picture {
    fn from(frame: Captured) -> Self {
        Self::Memory(frame)
    }
}

impl Picture {
    pub fn size(&self) -> (u32, u32) {
        match self {
            Self::Memory(frame) => (frame.width, frame.height),
            Self::Card { width, height, .. } => (*width, *height),
        }
    }

    pub fn memory(self) -> Option<Captured> {
        match self {
            Self::Memory(frame) => Some(frame),
            Self::Card { .. } => None,
        }
    }

    /// Whether both certainly show the same. Pixels on a card are not compared.
    pub(crate) fn same(&self, other: &Self) -> bool {
        matches!((self, other), (Self::Memory(a), Self::Memory(b)) if a == b)
    }

    pub(crate) fn full(&self) -> Self {
        match self {
            Self::Memory(frame) => Self::Memory(Captured {
                width: frame.width,
                height: frame.height,
                bgra: frame.bgra.clone(),
            }),
            Self::Card {
                width,
                height,
                card,
            } => Self::Card {
                width: *width,
                height: *height,
                card: card.clone(),
            },
        }
    }

    pub(crate) fn half(&self) -> Self {
        match self {
            Self::Memory(frame) => Self::Memory(frame.half()),
            Self::Card {
                width,
                height,
                card,
            } => Self::Card {
                width: (width / 2) & !1,
                height: (height / 2) & !1,
                card: card.clone(),
            },
        }
    }
}
