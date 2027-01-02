//! What the controller asks of the picture, and what the host tells about it.

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

/// More resolutions than this would not fit one packet.
pub(crate) const MAX_SCREENS: usize = 32;
const MAX_NAME: usize = 32;
const LINES: std::ops::RangeInclusive<u32> = 360..=4320;

/// The wishes of the controller. What is left out stays as the host has it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct VideoSettings {
    /// Grows with every change, so a late copy of an earlier one is recognized.
    pub revision: u32,
    pub fps: Option<u32>,
    pub mbps: Option<u32>,
    /// The sent picture has at most this many lines.
    pub lines: Option<u32>,
    /// The resolution of the screen of the host.
    pub screen: Option<(u32, u32)>,
    /// Whether it wants to hear what the host plays.
    pub sound: bool,
}

impl VideoSettings {
    fn is_valid(&self) -> bool {
        self.fps.is_none_or(|fps| (1..=120).contains(&fps))
            && self.mbps.is_none_or(|mbps| (1..=100).contains(&mbps))
            && self.lines.is_none_or(|lines| LINES.contains(&lines))
    }
}

/// What the host does at the moment. A controller that gets none talks to an older host, which
/// has no settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct VideoReport {
    /// The revision of the settings that are in force.
    pub revision: u32,
    pub codec: String,
    pub encoder: String,
    pub encode_ms: f32,
    /// From the start of the capture until the picture is encoded.
    pub delay_ms: f32,
    pub fps: u32,
    pub mbps: u32,
    /// The size of the sent pictures.
    pub picture: (u32, u32),
    /// The resolution of the screen, and those it can change to.
    pub screen: (u32, u32),
    pub screens: Vec<(u32, u32)>,
    /// Whether it takes the movements of a captured mouse and the side buttons. Older hosts do not.
    pub full_mouse: bool,
    /// Whether the program in front hides the pointer, if the desktop tells.
    pub pointer_hidden: Option<bool>,
    /// Whether it can emulate gamepads.
    pub gamepads: bool,
    /// Whether it can send what it plays.
    pub sound: bool,
}

impl VideoReport {
    /// What can be shown of it, or nothing if it makes no sense. A host can claim anything.
    pub(crate) fn checked(mut self) -> Option<Self> {
        let rates = VideoSettings {
            fps: Some(self.fps),
            mbps: Some(self.mbps),
            ..Default::default()
        };
        self.screens.truncate(MAX_SCREENS);
        for name in [&mut self.codec, &mut self.encoder] {
            *name = name.chars().take(MAX_NAME).collect();
        }
        (rates.is_valid() && self.encode_ms.is_finite() && self.delay_ms.is_finite())
            .then_some(self)
    }
}

/// The end of the transport, which carries both over the network.
pub(crate) struct SettingsLink {
    settings: watch::Sender<VideoSettings>,
    pub report: watch::Receiver<VideoReport>,
}

/// The end of the capture, which applies the settings.
pub(crate) struct SettingsDesk {
    pub settings: watch::Receiver<VideoSettings>,
    pub report: watch::Sender<VideoReport>,
}

pub(crate) fn settings_pair() -> (SettingsLink, SettingsDesk) {
    let (settings, asked) = watch::channel(VideoSettings::default());
    let (report, told) = watch::channel(VideoReport::default());
    let link = SettingsLink {
        settings,
        report: told,
    };
    let desk = SettingsDesk {
        settings: asked,
        report,
    };
    (link, desk)
}

impl SettingsLink {
    /// Takes settings from the controller unless they are outdated or make no sense.
    pub fn ask(&self, wanted: VideoSettings) -> bool {
        wanted.is_valid()
            && self.settings.send_if_modified(|held| {
                let newer = wanted.revision > held.revision;
                if newer {
                    *held = wanted;
                }
                newer
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_copies_and_impossible_settings_change_nothing() {
        let (link, mut desk) = settings_pair();
        let wanted = |revision, fps| VideoSettings {
            revision,
            fps: Some(fps),
            ..Default::default()
        };
        assert!(link.ask(wanted(2, 30)));
        assert!(!link.ask(wanted(1, 60)));
        assert!(!link.ask(wanted(2, 60)));
        assert!(!link.ask(wanted(3, 0)));
        assert!(!link.ask(wanted(3, 500)));
        assert_eq!(*desk.settings.borrow_and_update(), wanted(2, 30));
        assert!(!desk.settings.has_changed().unwrap());
    }

    #[test]
    fn a_report_is_cut_to_what_can_be_shown_or_makes_no_sense() {
        let report = VideoReport {
            fps: 60,
            mbps: 15,
            codec: "H.264".into(),
            encoder: "½".repeat(5000),
            screens: vec![(800, 600); 5000],
            ..Default::default()
        };
        let shown = report.clone().checked().unwrap();
        assert_eq!(shown.codec, "H.264");
        assert_eq!(
            (shown.encoder.as_str(), shown.screens.len()),
            (&*"½".repeat(32), 32)
        );
        for wrong in [
            VideoReport {
                fps: 100_000,
                ..report.clone()
            },
            VideoReport {
                mbps: 0,
                ..report.clone()
            },
            VideoReport {
                encode_ms: f32::INFINITY,
                ..report
            },
        ] {
            assert_eq!(wrong.checked(), None);
        }
    }

    #[test]
    fn newer_programs_may_add_fields_and_leave_others_out() {
        let text = r#"{"revision":3,"mbps":30,"hdr":true}"#;
        let settings: VideoSettings = serde_json::from_str(text).unwrap();
        assert_eq!((settings.mbps, settings.fps), (Some(30), None));
    }
}
