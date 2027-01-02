//! What the encoder does next, from what the controller says about the pictures.

use crate::{
    rate::Rate,
    video_settings::{SettingsDesk, SettingsLink, VideoReport, VideoSettings, settings_pair},
};
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio::sync::watch;

/// Between two refreshes of the whole picture, however often the controller asks.
const REFRESH_INTERVAL: Duration = Duration::from_millis(250);

/// The transport tells it what arrives, the encoder asks it what to do.
#[derive(Clone)]
pub(crate) struct Steering(Arc<Shared>);

struct Shared {
    /// The bitrate of this machine, which applies as long as the controller wants no other.
    mbps: u32,
    link: SettingsLink,
    state: Mutex<State>,
}

struct State {
    rate: Rate,
    keyframe: bool,
    next_refresh: Instant,
}

fn bits(mbps: u32) -> u32 {
    mbps * 1_000_000
}

impl Steering {
    /// For a new session, which starts with a keyframe. The other end belongs to the capture.
    pub fn new(now: Instant, mbps: u32) -> (Self, SettingsDesk) {
        let mbps = mbps.clamp(1, 100);
        let (link, desk) = settings_pair();
        let state = Mutex::new(State {
            rate: Rate::new(now, bits(mbps)),
            keyframe: true,
            next_refresh: now,
        });
        (Self(Arc::new(Shared { mbps, link, state })), desk)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap()
    }

    /// Takes the wishes of the controller, unless they are outdated or make no sense.
    pub fn ask(&self, wanted: VideoSettings) {
        let mut state = self.state();
        if self.0.link.ask(wanted) {
            state
                .rate
                .set_limit(bits(wanted.mbps.unwrap_or(self.0.mbps)));
        }
    }

    /// The last packet that arrived, all that were lost, and the round trip in milliseconds.
    pub fn feedback(&self, now: Instant, sequence: u32, total_lost: u32, rtt: Option<u32>) {
        self.state().rate.feedback(now, sequence, total_lost, rtt);
    }

    /// The next picture has to be complete, as the controller or the encoder lost one.
    pub fn ask_keyframe(&self) {
        self.state().keyframe = true;
    }

    /// The controller wants to see the whole picture anew.
    pub fn refresh(&self, now: Instant) {
        let mut state = self.state();
        if now >= state.next_refresh {
            state.next_refresh = now + REFRESH_INTERVAL;
            state.keyframe = true;
        }
    }

    /// How many bits may leave in a second, if the link was full a short time ago. Small queues
    /// on the way drop the end of a picture that comes all at once.
    pub fn pace(&self, now: Instant) -> Option<u32> {
        let rate = &self.state().rate;
        rate.is_tight(now).then(|| rate.bitrate() / 2 * 3)
    }

    pub fn bitrate(&self) -> u32 {
        self.state().rate.bitrate()
    }

    /// Whether the next picture has to be complete. The request is done with this.
    pub fn take_keyframe(&self) -> bool {
        std::mem::take(&mut self.state().keyframe)
    }

    /// What the host tells the controller.
    pub fn reports(&self) -> watch::Receiver<VideoReport> {
        self.0.link.report.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_controller_limits_the_bitrate_until_it_leaves_it_to_the_machine_again() {
        let mut now = Instant::now();
        let (steering, desk) = Steering::new(now, 30);
        assert_eq!(steering.bitrate(), 4_000_000);
        // A short round trip without losses allows everything.
        let mut sequence = 0;
        let mut arrives = || {
            sequence += 1000;
            now += Duration::from_secs(1);
            steering.feedback(now, sequence, 0, Some(2));
            steering.bitrate()
        };
        assert_eq!(arrives(), 30_000_000);

        let wanted = |revision, mbps| VideoSettings {
            revision,
            mbps,
            ..Default::default()
        };
        steering.ask(wanted(2, Some(5)));
        assert_eq!(steering.bitrate(), 5_000_000);
        steering.ask(wanted(1, Some(50)));
        steering.ask(wanted(3, Some(5000)));
        assert_eq!(arrives(), 5_000_000);
        assert_eq!(*desk.settings.borrow(), wanted(2, Some(5)));

        steering.ask(wanted(3, Some(50)));
        assert_eq!(arrives(), 50_000_000);
        steering.ask(wanted(4, None));
        assert_eq!(steering.bitrate(), 30_000_000);
        assert_eq!(arrives(), 30_000_000);
    }

    #[test]
    fn all_who_want_a_keyframe_get_the_same_one() {
        let now = Instant::now();
        let (steering, _desk) = Steering::new(now, 15);
        let encoder = steering.clone();
        assert!(encoder.take_keyframe());
        assert!(!encoder.take_keyframe());
        steering.ask_keyframe();
        steering.ask_keyframe();
        assert!(encoder.take_keyframe());
        assert!(!encoder.take_keyframe());

        let asked = [0, 100, 249, 250, 300, 600].map(|ms| {
            steering.refresh(now + Duration::from_millis(ms));
            encoder.take_keyframe()
        });
        assert_eq!(asked, [true, false, false, true, false, true]);
    }
}
