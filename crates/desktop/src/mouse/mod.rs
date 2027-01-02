//! The mouse of this computer while it only tells how far it moves, as games want it.

#[cfg(target_os = "linux")]
pub(crate) mod wayland;
#[cfg(windows)]
pub(crate) mod windows;
#[cfg(target_os = "linux")]
pub(crate) mod x11;

use tokio::sync::mpsc;

/// Sends each movement, before the desktop speeds it up.
pub(crate) type Moved = mpsc::UnboundedSender<(f64, f64)>;

/// The pointer stays inside the window until this is dropped.
pub(crate) struct Hold(#[allow(dead_code, reason = "dropping it lets go")] Box<dyn std::any::Any>);

impl Hold {
    pub(crate) fn new(hold: impl std::any::Any) -> Self {
        Self(Box::new(hold))
    }
}
