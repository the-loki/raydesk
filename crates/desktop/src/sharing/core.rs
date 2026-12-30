//! What this machine shares and what each sharing window shows, without any window.

use crate::{
    theme::{PILL_EXPANDED_HEIGHT, PILL_HEIGHT, PILL_WIDTH},
    tray::TrayState,
    ui::format_bytes,
};
use raydesk_client::{access::Access, api::Machine, host::HostOptions, settings::Settings};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const FILE_NOTICE_TTL: Duration = Duration::from_secs(10);
const CLEAN_RECONNECT_DELAY: Duration = Duration::from_millis(350);
const ERROR_RECONNECT_DELAY: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RailDotTone {
    Enrolled,
    SharingOnline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PillTone {
    ActiveController,
    Standby,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FileToastView {
    pub name: String,
    pub formatted_size: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PillView {
    pub title: String,
    pub width: f32,
    pub height: f32,
    pub tone: PillTone,
    pub label: String,
    pub file_toast: Option<FileToastView>,
}

impl PillView {
    /// Nobody controls this machine and no file has just arrived.
    pub(crate) fn is_idle(&self) -> bool {
        self.tone != PillTone::ActiveController && self.file_toast.is_none()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MainSharingView {
    Unenrolled { status: String },
    Enrolled(Box<EnrolledView>),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EnrolledView {
    pub id: i64,
    pub organization: String,
    /// The account that connects without a secret, unless an older server did not name it.
    pub account: String,
    /// Hidden from whoever is in control, who could use it later.
    pub code: Option<String>,
    pub has_password: bool,
    pub fps: u32,
    pub mbps: u32,
    pub inbox: PathBuf,
    pub status: String,
    pub phase: EnrolledPhase,
}

impl EnrolledView {
    pub(crate) fn is_live(&self) -> bool {
        matches!(self.phase, EnrolledPhase::Live { .. })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum EnrolledPhase {
    Standby,
    ConfirmUnpair,
    Live { controller: Option<String> },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SharingProjection {
    pub rail_dot: Option<RailDotTone>,
    pub main_page: MainSharingView,
    pub pill_window: Option<PillView>,
}

#[derive(Clone, Debug)]
struct ReceivedFileNotice {
    name: String,
    bytes: u64,
    path: PathBuf,
    expires_at: Instant,
}

pub(crate) struct HostSharingCore {
    machine: Option<Arc<Machine>>,
    options: HostOptions,
    active: bool,
    confirm_remove: bool,
    status: String,
    controller: Option<String>,
    recent_file: Option<ReceivedFileNotice>,
}

impl HostSharingCore {
    pub(crate) fn new(machine: Option<Arc<Machine>>, status: String, settings: &Settings) -> Self {
        Self {
            machine,
            options: HostOptions {
                access: Access::new(settings.password.clone()),
                fps: settings.fps,
                mbps: settings.mbps,
                ..Default::default()
            },
            active: false,
            confirm_remove: false,
            status,
            controller: None,
            recent_file: None,
        }
    }

    pub(crate) fn machine(&self) -> Option<&Arc<Machine>> {
        self.machine.as_ref()
    }

    pub(crate) fn set_machine(&mut self, machine: Option<Arc<Machine>>) {
        self.machine = machine;
    }

    pub(crate) fn options(&self) -> &HostOptions {
        &self.options
    }

    /// Puts the choices that the next start has to resume into the settings.
    pub(crate) fn store(&self, settings: &mut Settings) {
        settings.share = self.active;
        settings.password = self.options.access.password();
        settings.fps = self.options.fps;
        settings.mbps = self.options.mbps;
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active
    }

    pub(crate) fn tray_state(&self) -> TrayState {
        match (&self.machine, self.active, &self.controller) {
            (None, ..) => TrayState::NotEnrolled,
            (_, false, _) => TrayState::NotShared,
            (_, true, None) => TrayState::Shared,
            (_, true, Some(user)) => TrayState::Controlled(user.clone()),
        }
    }

    pub(crate) fn is_confirming_remove(&self) -> bool {
        self.confirm_remove
    }

    pub(crate) fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
    }

    pub(crate) fn clear_status(&mut self) {
        self.status.clear();
    }

    pub(crate) fn set_video_preset(&mut self, fps: u32, mbps: u32) {
        if !self.active {
            self.options.fps = fps;
            self.options.mbps = mbps;
        }
    }

    /// Whoever is in control must not arrange their own return.
    pub(crate) fn renew_code(&mut self) {
        if self.controller.is_none() {
            self.options.access.renew_code();
        }
    }

    /// Whether the password changed.
    pub(crate) fn set_password(&mut self, hash: Option<String>) -> bool {
        let free = self.controller.is_none();
        if free {
            self.options.access.set_password(hash);
        }
        free
    }

    pub(crate) fn set_confirm_remove(&mut self, confirm: bool) {
        if !self.active {
            self.confirm_remove = confirm;
        }
    }

    pub(crate) fn finish_unpair(&mut self, error: Option<String>) {
        if let Some(err) = error {
            self.status = t!("sharing.unpair_failed", reason = err).into();
        } else {
            self.machine = None;
            self.status.clear();
            self.options = HostOptions::default();
        }
        self.confirm_remove = false;
    }

    pub(crate) fn start_sharing(&mut self) -> bool {
        if self.active || self.confirm_remove || self.machine.is_none() {
            return false;
        }
        self.active = true;
        self.status.clear();
        self.controller = None;
        true
    }

    pub(crate) fn stop_sharing(&mut self) {
        self.active = false;
        self.controller = None;
        self.recent_file = None;
        self.status.clear();
    }

    pub(crate) fn on_host_ready(&mut self) {
        self.controller = None;
        self.status.clear();
    }

    pub(crate) fn on_session_active(&mut self, user: String) {
        self.controller = Some(user);
    }

    pub(crate) fn on_file_received(
        &mut self,
        name: String,
        bytes: u64,
        path: PathBuf,
        now: Instant,
    ) {
        self.recent_file = Some(ReceivedFileNotice {
            name,
            bytes,
            path,
            expires_at: now + FILE_NOTICE_TTL,
        });
    }

    pub(crate) fn on_connection_ended(&mut self, error: Option<String>) -> Duration {
        self.controller = None;
        match error {
            None => {
                self.status.clear();
                CLEAN_RECONNECT_DELAY
            }
            Some(err) => {
                self.status = t!("sharing.retrying", reason = err).into();
                ERROR_RECONNECT_DELAY
            }
        }
    }

    pub(crate) fn tick(&mut self, now: Instant) {
        self.recent_file.take_if(|f| now >= f.expires_at);
    }

    pub(crate) fn next_wake_at(&self, now: Instant) -> Option<Instant> {
        let file = self.recent_file.as_ref()?;
        (now < file.expires_at).then_some(file.expires_at)
    }

    fn build_pill_view(&self, now: Instant) -> Option<PillView> {
        if !self.active {
            return None;
        }
        let file_toast = self
            .recent_file
            .as_ref()
            .filter(|f| now < f.expires_at)
            .map(|f| FileToastView {
                name: f.name.clone(),
                formatted_size: format_bytes(f.bytes),
                path: f.path.clone(),
            });
        let (tone, label) = if let Some(user) = &self.controller {
            (
                PillTone::ActiveController,
                t!("sharing.controlled", user = user),
            )
        } else {
            (
                PillTone::Standby,
                t!("sharing.pill_shared", fps = self.options.fps),
            )
        };
        let height = if file_toast.is_some() {
            PILL_EXPANDED_HEIGHT
        } else {
            PILL_HEIGHT
        };
        Some(PillView {
            title: t!("sharing.window").into(),
            width: PILL_WIDTH,
            height,
            tone,
            label: label.into(),
            file_toast,
        })
    }

    pub(crate) fn projection(&self, now: Instant) -> SharingProjection {
        let rail_dot = if self.active {
            Some(RailDotTone::SharingOnline)
        } else if self.machine.is_some() {
            Some(RailDotTone::Enrolled)
        } else {
            None
        };

        let pill_window = self.build_pill_view(now);

        let main_page = match &self.machine {
            None => MainSharingView::Unenrolled {
                status: self.status.clone(),
            },
            Some(machine) => MainSharingView::Enrolled(Box::new(EnrolledView {
                id: machine.enrollment.id,
                organization: machine.enrollment.organization.clone(),
                account: machine.enrollment.account.clone(),
                code: self
                    .controller
                    .is_none()
                    .then(|| self.options.access.code()),
                has_password: self.options.access.password().is_some(),
                fps: self.options.fps,
                mbps: self.options.mbps,
                inbox: self.options.inbox.clone(),
                status: self.status.clone(),
                phase: if self.confirm_remove {
                    EnrolledPhase::ConfirmUnpair
                } else if self.active {
                    EnrolledPhase::Live {
                        controller: self.controller.clone(),
                    }
                } else {
                    EnrolledPhase::Standby
                },
            })),
        };

        SharingProjection {
            rail_dot,
            main_page,
            pill_window,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EnrolledPhase, EnrolledView, FILE_NOTICE_TTL, HostSharingCore, MainSharingView, PillTone,
        RailDotTone,
    };
    use crate::theme::{PILL_EXPANDED_HEIGHT, PILL_HEIGHT, PILL_WIDTH};
    use raydesk_client::{api::Machine, settings::Settings};
    use raydesk_shared::Enrollment;
    use std::{
        path::PathBuf,
        sync::Arc,
        time::{Duration, Instant},
    };

    fn enrolled_machine() -> Arc<Machine> {
        Arc::new(Machine {
            server: "http://127.0.0.1:9120".into(),
            enrollment: Enrollment {
                id: 7,
                token: "host-secret-token".into(),
                organization: "4K 渲染集群".into(),
                account: "alice".into(),
            },
        })
    }

    fn sharing(settings: &Settings) -> HostSharingCore {
        HostSharingCore::new(Some(enrolled_machine()), String::new(), settings)
    }

    fn enrolled(core: &HostSharingCore) -> EnrolledView {
        let MainSharingView::Enrolled(view) = core.projection(Instant::now()).main_page else {
            panic!("expected the enrolled page");
        };
        *view
    }

    #[test]
    fn a_connection_error_stays_visible_while_sharing_waits_to_retry() {
        let mut core = sharing(&Settings::default());
        assert!(core.start_sharing());
        core.on_connection_ended(Some("信令中断".into()));
        let waiting = enrolled(&core);
        assert!(matches!(waiting.phase, EnrolledPhase::Live { .. }));
        assert_eq!(waiting.status, "信令中断 · retrying in 5 s");

        core.on_host_ready();
        assert_eq!(enrolled(&core).status, "");
    }

    #[test]
    fn the_pill_names_the_controller_and_shows_a_received_file_for_ten_seconds() {
        let t0 = Instant::now();
        let mut core = sharing(&Settings::default());
        let idle = core.projection(t0);
        assert_eq!(idle.rail_dot, Some(RailDotTone::Enrolled));
        assert!(idle.pill_window.is_none());

        core.set_video_preset(120, 30);
        assert!(core.start_sharing());
        let standby = core.projection(t0);
        assert_eq!(standby.rail_dot, Some(RailDotTone::SharingOnline));
        let pill = standby.pill_window.unwrap();
        assert_eq!(
            (pill.title.as_str(), pill.width, pill.height),
            ("Raydesk sharing", PILL_WIDTH, PILL_HEIGHT)
        );
        assert_eq!(pill.tone, PillTone::Standby);
        assert_eq!(pill.label, "Sharing · 120fps");

        core.on_session_active("alice".into());
        core.on_file_received(
            "设计稿.pdf".into(),
            2048,
            PathBuf::from("/tmp/Raydesk/设计稿.pdf"),
            t0,
        );
        assert_eq!(core.next_wake_at(t0), Some(t0 + FILE_NOTICE_TTL));
        let expanded = core
            .projection(t0 + Duration::from_secs(3))
            .pill_window
            .unwrap();
        assert_eq!(
            (expanded.width, expanded.height),
            (PILL_WIDTH, PILL_EXPANDED_HEIGHT)
        );
        assert_eq!(expanded.tone, PillTone::ActiveController);
        assert_eq!(expanded.label, "alice in control");
        let toast = expanded.file_toast.expect("expanded inbox file toast");
        assert_eq!(toast.name, "设计稿.pdf");
        assert_eq!(toast.formatted_size, "2.0 KiB");

        core.tick(t0 + FILE_NOTICE_TTL);
        let collapsed = core.projection(t0 + FILE_NOTICE_TTL).pill_window.unwrap();
        assert_eq!(collapsed.height, PILL_HEIGHT);
        assert!(collapsed.file_toast.is_none());
        assert_eq!(core.next_wake_at(t0 + FILE_NOTICE_TTL), None);

        assert_eq!(
            core.on_connection_ended(Some("信令中断".into())),
            Duration::from_secs(5)
        );
        assert_eq!(core.on_connection_ended(None), Duration::from_millis(350));

        core.stop_sharing();
        assert!(!core.is_active());
        assert!(core.projection(t0).pill_window.is_none());
    }

    #[test]
    fn a_restart_resumes_the_switch_and_the_password_but_not_the_code() {
        let mut settings = Settings::default();
        let mut core = sharing(&settings);
        core.set_video_preset(120, 30);
        assert!(core.set_password(Some("hash".into())));
        assert!(core.start_sharing());
        core.store(&mut settings);
        assert!(settings.share);

        let mut later = sharing(&settings);
        assert_eq!((later.options().fps, later.options().mbps), (120, 30));
        assert!(enrolled(&later).has_password);
        assert_ne!(enrolled(&later).code, enrolled(&core).code);

        assert!(later.start_sharing());
        later.stop_sharing();
        later.store(&mut settings);
        assert!(!settings.share && settings.password.is_some());
    }

    #[test]
    fn whoever_is_in_control_neither_sees_nor_changes_what_lets_them_in_again() {
        let mut core = sharing(&Settings::default());
        assert!(core.start_sharing());
        let code = enrolled(&core).code.unwrap();
        core.renew_code();
        let renewed = enrolled(&core).code.unwrap();
        assert_ne!(renewed, code);

        core.on_session_active("bob".into());
        assert_eq!(enrolled(&core).code, None);
        core.renew_code();
        assert!(!core.set_password(Some("hash".into())));
        core.on_connection_ended(None);
        assert_eq!(enrolled(&core).code, Some(renewed));
        assert!(!enrolled(&core).has_password);
    }

    #[test]
    fn only_a_finished_unpairing_forgets_the_password() {
        let mut core = sharing(&Settings::default());
        core.set_password(Some("hash".into()));
        core.finish_unpair(Some("offline".into()));
        assert!(enrolled(&core).has_password);
        core.finish_unpair(None);
        assert!(core.machine().is_none() && core.options().access.password().is_none());
    }
}
