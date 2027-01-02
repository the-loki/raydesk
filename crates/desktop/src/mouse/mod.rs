//! The mouse of this computer while it only tells how far it moves, as games want it.

#[cfg(target_os = "linux")]
pub(crate) mod wayland;
#[cfg(windows)]
pub(crate) mod windows;
#[cfg(target_os = "linux")]
pub(crate) mod x11;

use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::{self, error::TrySendError};

/// How far the mouse has moved since this was asked last, before the desktop speeds it up.
#[derive(Clone, Default)]
pub(crate) struct Sum(Arc<Mutex<(f64, f64)>>);

impl Sum {
    pub(crate) fn take(&self) -> (f64, f64) {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

/// Where the movements are told. The receiver learns that there are some.
pub(crate) struct Moved {
    sum: Sum,
    news: mpsc::Sender<()>,
}

impl Moved {
    pub(crate) fn new(sum: Sum) -> (Self, mpsc::Receiver<()>) {
        let (news, receiver) = mpsc::channel(1);
        (Self { sum, news }, receiver)
    }

    /// Returns whether anybody still wants to know.
    pub(crate) fn tell(&self, by: (f64, f64)) -> bool {
        let mut sum = self.sum.0.lock().unwrap();
        *sum = (sum.0 + by.0, sum.1 + by.1);
        drop(sum);
        // News that wait already stand for these as well.
        !matches!(self.news.try_send(()), Err(TrySendError::Closed(())))
    }
}

/// The pointer stays inside the window until this is dropped.
pub(crate) struct Hold(#[allow(dead_code, reason = "dropping it lets go")] Box<dyn std::any::Any>);

impl Hold {
    pub(crate) fn new(hold: impl std::any::Any) -> Self {
        Self(Box::new(hold))
    }
}
