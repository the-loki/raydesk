//! What the user sets about the picture of a session, and what the host tells about it.

use raydesk_client::{
    settings::{Fit, PictureSettings},
    video_settings::{VideoReport, VideoSettings},
};

pub(crate) type Size = (u32, u32);

const LINES: [u32; 3] = [1440, 1080, 720];
const RATES: [u32; 3] = [30, 60, 120];
const MEGABITS: [u32; 4] = [5, 15, 30, 50];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    /// The most lines that are sent, or all of them.
    Lines(Option<u32>),
    Fit(Fit),
    Fps(u32),
    Mbps(u32),
}

/// The settings of one session. All but the resolution of the other screen are remembered for the
/// next one. An older host never reports, and is asked for nothing.
#[derive(Default)]
pub(crate) struct Picture {
    kept: PictureSettings,
    screen: Option<Size>,
    original: Size,
    report: Option<VideoReport>,
    revision: u32,
}

impl Picture {
    pub(crate) fn new(kept: PictureSettings) -> Self {
        Self {
            kept,
            ..Default::default()
        }
    }

    pub(crate) fn kept(&self) -> PictureSettings {
        self.kept
    }

    pub(crate) fn report(&self) -> Option<&VideoReport> {
        self.report.as_ref()
    }

    /// Returns what the host is to be asked now that it is known to listen.
    pub(crate) fn on_report(&mut self, report: VideoReport) -> Option<VideoSettings> {
        let screen = report.screen;
        if self.report.replace(report).is_some() {
            return None;
        }
        self.original = screen;
        let wishes = [self.kept.fps, self.kept.mbps, self.kept.lines];
        wishes.iter().any(Option::is_some).then(|| self.ask())
    }

    /// Returns what the host is to be asked, if it has a part in the choice.
    pub(crate) fn choose(&mut self, choice: Choice) -> Option<VideoSettings> {
        match choice {
            Choice::Lines(lines) => self.kept.lines = lines,
            Choice::Fps(fps) => self.kept.fps = Some(fps),
            Choice::Mbps(mbps) => self.kept.mbps = Some(mbps),
            Choice::Fit(fit) => {
                self.kept.fit = fit;
                return None;
            }
        }
        self.report.is_some().then(|| self.ask())
    }

    /// Chooses a resolution for the other screen, or the one it had at first.
    pub(crate) fn choose_screen(&mut self, size: Option<Size>) -> VideoSettings {
        self.screen = size;
        self.ask()
    }

    fn ask(&mut self) -> VideoSettings {
        self.revision += 1;
        VideoSettings {
            revision: self.revision,
            fps: self.kept.fps,
            mbps: self.kept.mbps,
            lines: self.kept.lines,
            screen: self.screen,
        }
    }

    /// The resolution that the other screen had at first, and the chosen one. Nothing if it
    /// cannot change.
    pub(crate) fn screen(&self) -> Option<(Size, Option<Size>)> {
        (!self.screens().is_empty()).then_some((self.original, self.screen))
    }

    pub(crate) fn screens(&self) -> &[Size] {
        self.report.as_ref().map_or(&[], |report| &report.screens)
    }

    /// What there is to choose from otherwise, each with the choice that holds.
    pub(crate) fn lines(&self) -> Vec<(Vec<Choice>, Choice)> {
        let fits = [Fit::Contain, Fit::Stretch, Fit::Original];
        let fit = (fits.map(Choice::Fit).into(), Choice::Fit(self.kept.fit));
        let Some(report) = &self.report else {
            return vec![fit];
        };
        let fewer = |lines: &u32| *lines < report.screen.1;
        let sizes = LINES.into_iter().filter(fewer).map(Some);
        let sizes = std::iter::once(None).chain(sizes).map(Choice::Lines);
        let fps = self.kept.fps.unwrap_or(report.fps);
        let mbps = self.kept.mbps.unwrap_or(report.mbps);
        vec![
            (
                sizes.collect(),
                Choice::Lines(self.kept.lines.filter(fewer)),
            ),
            fit,
            (with_current(&RATES, fps, Choice::Fps), Choice::Fps(fps)),
            (
                with_current(&MEGABITS, mbps, Choice::Mbps),
                Choice::Mbps(mbps),
            ),
        ]
    }
}

/// The usual choices, and the one that holds if it is none of them.
fn with_current(usual: &[u32], current: u32, choice: fn(u32) -> Choice) -> Vec<Choice> {
    let mut all = [usual, &[current]].concat();
    all.sort_unstable();
    all.dedup();
    all.into_iter().map(choice).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report() -> VideoReport {
        VideoReport {
            fps: 60,
            mbps: 20,
            screen: (1920, 1080),
            screens: vec![(1920, 1080), (1280, 720)],
            ..Default::default()
        }
    }

    #[test]
    fn an_older_host_is_asked_for_nothing_and_offers_the_display_only() {
        let mut picture = Picture::new(PictureSettings {
            fps: Some(30),
            ..Default::default()
        });
        assert_eq!(picture.choose(Choice::Fps(120)), None);
        assert_eq!(picture.choose(Choice::Fit(Fit::Stretch)), None);
        assert_eq!(picture.kept().fit, Fit::Stretch);
        assert_eq!(picture.lines().len(), 1);
        assert_eq!(picture.screen(), None);
    }

    #[test]
    fn what_was_remembered_is_asked_once_and_the_other_screen_only_when_chosen() {
        let mut picture = Picture::new(PictureSettings {
            lines: Some(720),
            ..Default::default()
        });
        let remembered = picture.on_report(report()).unwrap();
        assert_eq!(
            (remembered.revision, remembered.lines, remembered.fps),
            (1, Some(720), None)
        );
        assert_eq!(picture.on_report(report()), None);

        let other = picture.choose_screen(Some((1280, 720)));
        assert_eq!((other.revision, other.screen), (2, Some((1280, 720))));
        // The resolution it had stays on offer while another one is in force.
        picture.on_report(VideoReport {
            screen: (1280, 720),
            ..report()
        });
        assert_eq!(picture.screen(), Some(((1920, 1080), Some((1280, 720)))));
        assert_eq!(picture.choose_screen(None).screen, None);

        let mut untouched = Picture::default();
        assert_eq!(untouched.on_report(report()), None);
    }

    #[test]
    fn the_choices_fit_the_other_computer() {
        let mut picture = Picture::new(PictureSettings {
            lines: Some(1440),
            ..Default::default()
        });
        picture.on_report(report());
        let lines = picture.lines();
        // More lines than the screen has change nothing.
        assert_eq!(
            lines[0],
            (
                vec![Choice::Lines(None), Choice::Lines(Some(720))],
                Choice::Lines(None)
            )
        );
        assert_eq!(lines[2].1, Choice::Fps(60));
        assert_eq!(
            lines[3],
            (
                [5, 15, 20, 30, 50].map(Choice::Mbps).into(),
                Choice::Mbps(20)
            )
        );
    }
}
