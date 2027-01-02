//! What the user sets about the picture of a session, and what the host tells about it.

use raydesk_client::{
    settings::{Fit, Mouse, PictureSettings},
    video_settings::{VideoReport, VideoSettings},
};

pub(crate) type Size = (u32, u32);

const LINES: [u32; 3] = [1440, 1080, 720];
const RATES: [u32; 3] = [30, 60, 120];
const MEGABITS: [u32; 4] = [5, 15, 30, 50];

/// What there is to set, in the order of the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Setting {
    Screen,
    Lines,
    Fps,
    Mbps,
    Fit,
    Sound,
    Mouse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    /// The resolution of the other screen, or the one that it had at first.
    Screen(Option<Size>),
    /// The most lines that are sent, or all of them.
    Lines(Option<u32>),
    Fit(Fit),
    Mouse(Mouse),
    Fps(u32),
    Mbps(u32),
    Sound(bool),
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

    /// Whether the other computer knows movements without a place, and the side buttons.
    pub(crate) fn takes_full_mouse(&self) -> bool {
        self.report.as_ref().is_some_and(|report| report.full_mouse)
    }

    pub(crate) fn takes_gamepads(&self) -> bool {
        self.report.as_ref().is_some_and(|report| report.gamepads)
    }

    fn takes_sound(&self) -> bool {
        self.report.as_ref().is_some_and(|report| report.sound)
    }

    /// Whether the other computer is to get movements of the mouse instead of places.
    pub(crate) fn captures_mouse(&self) -> bool {
        let hidden = self
            .report
            .as_ref()
            .and_then(|report| report.pointer_hidden);
        self.takes_full_mouse()
            && match self.kept.mouse {
                Mouse::Auto => hidden == Some(true),
                Mouse::Captured => true,
                Mouse::Free => false,
            }
    }

    /// Returns what the host is to be asked now that it is known to listen.
    pub(crate) fn on_report(&mut self, report: VideoReport) -> Option<VideoSettings> {
        let screen = report.screen;
        if self.report.replace(report).is_some() {
            return None;
        }
        self.original = screen;
        let wishes = [self.kept.fps, self.kept.mbps, self.kept.lines];
        let hears = self.takes_sound() && !self.kept.muted;
        (hears || wishes.iter().any(Option::is_some)).then(|| self.ask())
    }

    /// Returns what the host is to be asked, if it has a part in the choice.
    pub(crate) fn choose(&mut self, choice: Choice) -> Option<VideoSettings> {
        match choice {
            Choice::Screen(size) => self.screen = size,
            Choice::Lines(lines) => self.kept.lines = lines,
            Choice::Fps(fps) => self.kept.fps = Some(fps),
            Choice::Mbps(mbps) => self.kept.mbps = Some(mbps),
            Choice::Sound(on) => self.kept.muted = !on,
            Choice::Fit(fit) => {
                self.kept.fit = fit;
                return None;
            }
            Choice::Mouse(mouse) => {
                self.kept.mouse = mouse;
                return None;
            }
        }
        self.report.is_some().then(|| self.ask())
    }

    fn ask(&mut self) -> VideoSettings {
        self.revision += 1;
        VideoSettings {
            revision: self.revision,
            fps: self.kept.fps,
            mbps: self.kept.mbps,
            lines: self.kept.lines,
            screen: self.screen,
            sound: self.takes_sound() && !self.kept.muted,
        }
    }

    /// The resolution that the other screen had at first.
    pub(crate) fn original(&self) -> Size {
        self.original
    }

    /// What the other computer lets the user set.
    pub(crate) fn settings(&self) -> Vec<Setting> {
        let Some(report) = &self.report else {
            return vec![Setting::Fit];
        };
        let screen = (!report.screens.is_empty()).then_some(Setting::Screen);
        let mouse = self.takes_full_mouse().then_some(Setting::Mouse);
        let sound = self.takes_sound().then_some(Setting::Sound);
        let others = [Setting::Lines, Setting::Fps, Setting::Mbps, Setting::Fit];
        let all = screen.into_iter().chain(others);
        all.chain(sound).chain(mouse).collect()
    }

    /// What there is to choose from, and the choice that holds.
    pub(crate) fn choices(&self, setting: Setting) -> (Vec<Choice>, Choice) {
        let (fps, mbps, height) = self.report.as_ref().map_or((0, 0, 0), |report| {
            (report.fps, report.mbps, report.screen.1)
        });
        match setting {
            Setting::Screen => {
                let screens = self.report.iter().flat_map(|report| &report.screens);
                let all = std::iter::once(None).chain(screens.copied().map(Some));
                (
                    all.map(Choice::Screen).collect(),
                    Choice::Screen(self.screen),
                )
            }
            Setting::Lines => {
                let fewer = |lines: &u32| *lines < height;
                let sizes = LINES.into_iter().filter(fewer).map(Some);
                let all = std::iter::once(None).chain(sizes).map(Choice::Lines);
                (all.collect(), Choice::Lines(self.kept.lines.filter(fewer)))
            }
            Setting::Fps => {
                let fps = self.kept.fps.unwrap_or(fps);
                (with_current(&RATES, fps, Choice::Fps), Choice::Fps(fps))
            }
            Setting::Mbps => {
                let mbps = self.kept.mbps.unwrap_or(mbps);
                let all = with_current(&MEGABITS, mbps, Choice::Mbps);
                (all, Choice::Mbps(mbps))
            }
            Setting::Fit => {
                let all = [Fit::Contain, Fit::Stretch, Fit::Original];
                (all.map(Choice::Fit).into(), Choice::Fit(self.kept.fit))
            }
            Setting::Sound => {
                let all = [true, false].map(Choice::Sound);
                (all.into(), Choice::Sound(!self.kept.muted))
            }
            Setting::Mouse => {
                let all = [Mouse::Auto, Mouse::Captured, Mouse::Free];
                let holds = Choice::Mouse(self.kept.mouse);
                (all.map(Choice::Mouse).into(), holds)
            }
        }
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
        assert_eq!(picture.settings(), [Setting::Fit]);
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

        let small = Choice::Screen(Some((1280, 720)));
        let other = picture.choose(small).unwrap();
        assert_eq!((other.revision, other.screen), (2, Some((1280, 720))));
        // The resolution it had stays on offer while another one is in force.
        picture.on_report(VideoReport {
            screen: (1280, 720),
            ..report()
        });
        assert_eq!(picture.original(), (1920, 1080));
        assert_eq!(picture.choices(Setting::Screen).1, small);
        assert_eq!(picture.choose(Choice::Screen(None)).unwrap().screen, None);

        let mut untouched = Picture::default();
        assert_eq!(untouched.on_report(report()), None);
    }

    #[test]
    fn the_sound_is_wanted_unless_the_user_switched_it_off() {
        let loud = VideoReport {
            sound: true,
            ..report()
        };
        let mut picture = Picture::default();
        let first = picture.on_report(loud.clone()).unwrap();
        assert!(first.sound);
        assert!(picture.settings().contains(&Setting::Sound));
        assert!(!picture.choose(Choice::Sound(false)).unwrap().sound);

        let mut next = Picture::new(picture.kept());
        assert_eq!(next.on_report(loud), None);
        assert_eq!(next.choices(Setting::Sound).1, Choice::Sound(false));

        // One that cannot send any is not asked, and there is nothing to set.
        let mut silent = Picture::default();
        silent.on_report(report());
        assert!(!silent.choose(Choice::Fps(30)).unwrap().sound);
        assert!(!silent.settings().contains(&Setting::Sound));
    }

    #[test]
    fn the_mouse_is_captured_while_the_program_there_hides_the_pointer_always_or_never() {
        let mut picture = Picture::default();
        let told = |picture: &mut Picture, full_mouse, pointer_hidden| {
            picture.on_report(VideoReport {
                full_mouse,
                pointer_hidden,
                ..report()
            });
            picture.captures_mouse()
        };
        // An older host would not understand the movements.
        assert_eq!(picture.choose(Choice::Mouse(Mouse::Captured)), None);
        assert!(!told(&mut picture, false, None));
        assert!(!picture.settings().contains(&Setting::Mouse));
        assert!(told(&mut picture, true, None));
        assert!(picture.settings().contains(&Setting::Mouse));
        assert_eq!(
            picture.choices(Setting::Mouse).1,
            Choice::Mouse(Mouse::Captured)
        );

        assert_eq!(picture.choose(Choice::Mouse(Mouse::Auto)), None);
        let hidden = [None, Some(false), Some(true)];
        assert_eq!(
            hidden.map(|hidden| told(&mut picture, true, hidden)),
            [false, false, true]
        );
        picture.choose(Choice::Mouse(Mouse::Free));
        assert!(!picture.captures_mouse());
        assert_eq!(picture.kept().mouse, Mouse::Free);
    }

    #[test]
    fn the_choices_fit_the_other_computer() {
        let mut picture = Picture::new(PictureSettings {
            lines: Some(1440),
            ..Default::default()
        });
        picture.on_report(report());
        assert_eq!(
            picture.settings(),
            [
                Setting::Screen,
                Setting::Lines,
                Setting::Fps,
                Setting::Mbps,
                Setting::Fit
            ]
        );
        let screens = [None, Some((1920, 1080)), Some((1280, 720))];
        assert_eq!(
            picture.choices(Setting::Screen),
            (screens.map(Choice::Screen).into(), Choice::Screen(None))
        );
        // More lines than the screen has change nothing.
        assert_eq!(
            picture.choices(Setting::Lines),
            (
                vec![Choice::Lines(None), Choice::Lines(Some(720))],
                Choice::Lines(None)
            )
        );
        assert_eq!(picture.choices(Setting::Fps).1, Choice::Fps(60));
        assert_eq!(
            picture.choices(Setting::Mbps),
            (
                [5, 15, 20, 30, 50].map(Choice::Mbps).into(),
                Choice::Mbps(20)
            )
        );

        // A computer whose screen cannot change does not offer it.
        picture.on_report(VideoReport {
            screens: Vec::new(),
            ..report()
        });
        assert!(!picture.settings().contains(&Setting::Screen));
    }
}
