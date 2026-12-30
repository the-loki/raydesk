//! What this machine shares and what each sharing window shows, without any window.

use crate::{
    theme::{CONSENT_HEIGHT, CONSENT_WIDTH, PILL_EXPANDED_HEIGHT, PILL_HEIGHT, PILL_WIDTH},
    tray::TrayState,
    ui::format_bytes,
};
use raydesk_client::{api::Machine, host::HostOptions, settings::Settings};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const CONSENT_COOLDOWN: Duration = Duration::from_millis(1000);
const CONSENT_TIMEOUT: Duration = Duration::from_secs(60);
const FILE_NOTICE_TTL: Duration = Duration::from_secs(10);
const CLEAN_RECONNECT_DELAY: Duration = Duration::from_millis(350);
const ERROR_RECONNECT_DELAY: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RailDotTone {
    Enrolled,
    SharingOnline,
    SharingUnattendedIdle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PillTone {
    ActiveController,
    UnattendedStandby,
    ManualStandby,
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
pub(crate) struct ConsentView {
    pub id: u64,
    pub title: String,
    pub width: f32,
    pub height: f32,
    pub user: String,
    pub organization: String,
    pub remaining_secs: u64,
    pub cooldown_complete: bool,
    pub approve_label: String,
    pub decline_label: String,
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
    pub fps: u32,
    pub mbps: u32,
    pub unattended: bool,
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
    Live {
        controller: Option<String>,
        summary: String,
        consent: Option<ConsentView>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SharingProjection {
    pub rail_dot: Option<RailDotTone>,
    pub main_page: MainSharingView,
    pub pill_window: Option<PillView>,
    pub consent_window: Option<ConsentView>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ConsentDecision {
    pub id: u64,
    pub allow: bool,
}

#[derive(Clone, Debug)]
struct PendingRequest {
    id: u64,
    user: String,
    requested_at: Instant,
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
    pending: Option<PendingRequest>,
    recent_file: Option<ReceivedFileNotice>,
    next_request_id: u64,
}

impl HostSharingCore {
    pub(crate) fn new(machine: Option<Arc<Machine>>, status: String, settings: &Settings) -> Self {
        Self {
            machine,
            options: HostOptions {
                unattended: settings.share && settings.unattended,
                fps: settings.fps,
                mbps: settings.mbps,
                ..Default::default()
            },
            active: false,
            confirm_remove: false,
            status,
            controller: None,
            pending: None,
            recent_file: None,
            next_request_id: 0,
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
        settings.unattended = self.options.unattended;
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

    pub(crate) fn has_pending_consent(&self) -> bool {
        self.pending.is_some()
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

    pub(crate) fn toggle_unattended(&mut self) {
        if !self.active {
            self.options.unattended = !self.options.unattended;
        }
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
        }
        self.confirm_remove = false;
        self.options = HostOptions::default();
    }

    pub(crate) fn start_sharing(&mut self) -> bool {
        if self.active || self.confirm_remove || self.machine.is_none() {
            return false;
        }
        self.active = true;
        self.status.clear();
        self.controller = None;
        self.pending = None;
        true
    }

    pub(crate) fn stop_sharing(&mut self) -> Option<ConsentDecision> {
        let canceled = self.pending.take().map(|p| ConsentDecision {
            id: p.id,
            allow: false,
        });
        self.active = false;
        self.controller = None;
        self.recent_file = None;
        self.status.clear();
        self.options.unattended = false;
        canceled
    }

    pub(crate) fn on_host_ready(&mut self) {
        self.controller = None;
        self.status.clear();
    }

    pub(crate) fn on_consent_requested(&mut self, user: String, now: Instant) -> u64 {
        self.next_request_id = self.next_request_id.wrapping_add(1);
        let id = self.next_request_id;
        self.pending = Some(PendingRequest {
            id,
            user,
            requested_at: now,
        });
        id
    }

    pub(crate) fn on_session_active(&mut self, user: String) {
        self.pending = None;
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
        self.pending = None;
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

    pub(crate) fn decide_click(&mut self, allow: bool) -> Option<ConsentDecision> {
        let pending = self.pending.take()?;
        Some(ConsentDecision {
            id: pending.id,
            allow,
        })
    }

    pub(crate) fn decide_key(&mut self, key: &str, now: Instant) -> Option<ConsentDecision> {
        let pending = self.pending.as_ref()?;
        let elapsed = now.saturating_duration_since(pending.requested_at);
        let allow = match key {
            "escape" => false,
            "enter" | "space" | " " if elapsed >= CONSENT_COOLDOWN => true,
            _ => return None,
        };
        let id = pending.id;
        self.pending = None;
        Some(ConsentDecision { id, allow })
    }

    pub(crate) fn tick(&mut self, now: Instant) -> Option<ConsentDecision> {
        if self
            .recent_file
            .as_ref()
            .is_some_and(|f| now >= f.expires_at)
        {
            self.recent_file = None;
        }
        if let Some(pending) = &self.pending
            && now.saturating_duration_since(pending.requested_at) >= CONSENT_TIMEOUT
        {
            let id = pending.id;
            self.pending = None;
            return Some(ConsentDecision { id, allow: false });
        }
        None
    }

    pub(crate) fn next_wake_at(&self, now: Instant) -> Option<Instant> {
        let mut earliest: Option<Instant> = None;
        let mut consider = |candidate: Instant| {
            earliest = Some(match earliest {
                Some(prev) => prev.min(candidate),
                None => candidate,
            });
        };
        if self.active {
            if let Some(file) = &self.recent_file
                && now < file.expires_at
            {
                consider(file.expires_at);
            }
            if let Some(pending) = &self.pending {
                let timeout_at = pending.requested_at + CONSENT_TIMEOUT;
                if now >= timeout_at {
                    consider(now);
                } else {
                    consider(timeout_at);
                    let cooldown_at = pending.requested_at + CONSENT_COOLDOWN;
                    if now < cooldown_at {
                        consider(cooldown_at);
                    }
                    let elapsed_secs = now
                        .saturating_duration_since(pending.requested_at)
                        .as_secs();
                    let next_second =
                        pending.requested_at + Duration::from_secs(elapsed_secs.saturating_add(1));
                    consider(next_second);
                }
            }
        }
        earliest
    }

    fn build_consent_view(&self, now: Instant) -> Option<ConsentView> {
        if !self.active {
            return None;
        }
        let pending = self.pending.as_ref()?;
        let elapsed = now.saturating_duration_since(pending.requested_at);
        let remaining_secs = CONSENT_TIMEOUT
            .saturating_sub(elapsed)
            .as_millis()
            .div_ceil(1000) as u64;
        let cooldown_complete = elapsed >= CONSENT_COOLDOWN;
        let organization = self
            .machine
            .as_ref()
            .map(|m| m.enrollment.organization.clone())
            .unwrap_or_else(|| t!("org.current").into());
        Some(ConsentView {
            id: pending.id,
            title: t!("consent.window").into(),
            width: CONSENT_WIDTH,
            height: CONSENT_HEIGHT,
            user: pending.user.clone(),
            organization,
            remaining_secs,
            cooldown_complete,
            approve_label: if cooldown_complete {
                t!("consent.allow_key")
            } else {
                t!("consent.allow")
            }
            .into(),
            decline_label: t!("consent.decline_key").into(),
        })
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
        } else if self.options.unattended {
            (
                PillTone::UnattendedStandby,
                t!("sharing.pill_unattended", fps = self.options.fps),
            )
        } else {
            (
                PillTone::ManualStandby,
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
            Some(if self.options.unattended && self.controller.is_none() {
                RailDotTone::SharingUnattendedIdle
            } else {
                RailDotTone::SharingOnline
            })
        } else if self.machine.is_some() {
            Some(RailDotTone::Enrolled)
        } else {
            None
        };

        let consent = self.build_consent_view(now);
        let pill_window = self.build_pill_view(now);

        let main_page = match &self.machine {
            None => MainSharingView::Unenrolled {
                status: self.status.clone(),
            },
            Some(machine) => MainSharingView::Enrolled(Box::new(EnrolledView {
                id: machine.enrollment.id,
                organization: machine.enrollment.organization.clone(),
                fps: self.options.fps,
                mbps: self.options.mbps,
                unattended: self.options.unattended,
                inbox: self.options.inbox.clone(),
                status: self.status.clone(),
                phase: if self.confirm_remove {
                    EnrolledPhase::ConfirmUnpair
                } else if self.active {
                    EnrolledPhase::Live {
                        controller: self.controller.clone(),
                        summary: match &self.controller {
                            Some(user) => t!(
                                "sharing.controlled_fps",
                                user = user,
                                fps = self.options.fps
                            ),
                            None => t!("sharing.waiting_fps", fps = self.options.fps),
                        }
                        .into(),
                        consent: consent.clone(),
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
            consent_window: consent,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CONSENT_COOLDOWN, CONSENT_TIMEOUT, ConsentView, EnrolledPhase, EnrolledView,
        FILE_NOTICE_TTL, HostSharingCore, MainSharingView, PillTone, RailDotTone,
    };
    use crate::theme::{
        CONSENT_HEIGHT, CONSENT_WIDTH, PILL_EXPANDED_HEIGHT, PILL_HEIGHT, PILL_WIDTH,
    };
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
            },
        })
    }

    fn sharing(settings: &Settings) -> HostSharingCore {
        HostSharingCore::new(Some(enrolled_machine()), String::new(), settings)
    }

    fn enrolled(page: MainSharingView) -> EnrolledView {
        let MainSharingView::Enrolled(view) = page else {
            panic!("expected the enrolled page");
        };
        *view
    }

    fn main_consent(page: MainSharingView) -> Option<ConsentView> {
        let EnrolledPhase::Live { consent, .. } = enrolled(page).phase else {
            panic!("expected the live phase");
        };
        consent
    }

    #[test]
    fn three_window_projections_enforce_cooldown_and_sixty_second_timeout_consistently() {
        let t0 = Instant::now();
        let mut core = sharing(&Settings::default());
        let initial = core.projection(t0);
        assert_eq!(initial.rail_dot, Some(RailDotTone::Enrolled));
        assert!(initial.pill_window.is_none());
        assert!(initial.consent_window.is_none());

        core.set_video_preset(120, 30);
        assert!(core.start_sharing());
        let standby = core.projection(t0);
        let pill = standby.pill_window.expect("pill window while sharing");
        assert_eq!(
            (pill.title.as_str(), pill.width, pill.height),
            ("Raydesk sharing", PILL_WIDTH, PILL_HEIGHT)
        );
        assert_eq!(pill.tone, PillTone::ManualStandby);
        assert_eq!(pill.label, "Sharing · 120fps");
        assert!(standby.consent_window.is_none());

        let req_id = core.on_consent_requested("alice".into(), t0);
        let during_cooldown = core.projection(t0 + Duration::from_millis(400));
        let card = during_cooldown
            .consent_window
            .expect("consent window while request pending");
        assert_eq!(
            (card.title.as_str(), card.width, card.height),
            ("Raydesk approval", CONSENT_WIDTH, CONSENT_HEIGHT)
        );
        assert_eq!(card.user, "alice");
        assert_eq!(card.organization, "4K 渲染集群");
        assert_eq!(card.remaining_secs, 60);
        assert!(!card.cooldown_complete);
        assert_eq!(card.approve_label, "Allow");
        assert_eq!(main_consent(during_cooldown.main_page), Some(card));

        assert!(
            core.decide_key("enter", t0 + Duration::from_millis(999))
                .is_none()
        );
        assert!(
            core.decide_key("space", t0 + Duration::from_millis(500))
                .is_none()
        );

        let after_cooldown = core.projection(t0 + CONSENT_COOLDOWN);
        let cooled_card = after_cooldown.consent_window.unwrap();
        assert!(cooled_card.cooldown_complete);
        assert_eq!(cooled_card.approve_label, "Allow Enter");
        assert_eq!(main_consent(after_cooldown.main_page), Some(cooled_card));

        let approved = core.decide_key("enter", t0 + CONSENT_COOLDOWN).unwrap();
        assert_eq!((approved.id, approved.allow), (req_id, true));
        assert!(
            core.projection(t0 + CONSENT_COOLDOWN)
                .consent_window
                .is_none()
        );

        let req2 = core.on_consent_requested("bobby".into(), t0);
        let declined = core
            .decide_key("escape", t0 + Duration::from_millis(50))
            .unwrap();
        assert_eq!((declined.id, declined.allow), (req2, false));

        let req3 = core.on_consent_requested("carol".into(), t0);
        assert!(core.tick(t0 + Duration::from_secs(59)).is_none());
        assert_eq!(
            core.projection(t0 + Duration::from_secs(59))
                .consent_window
                .unwrap()
                .remaining_secs,
            1
        );
        let timed_out = core.tick(t0 + CONSENT_TIMEOUT).unwrap();
        assert_eq!((timed_out.id, timed_out.allow), (req3, false));
        assert!(
            core.projection(t0 + CONSENT_TIMEOUT)
                .consent_window
                .is_none()
        );
    }

    #[test]
    fn a_connection_error_stays_visible_while_sharing_waits_to_retry() {
        let t0 = Instant::now();
        let mut core = sharing(&Settings::default());
        assert!(core.start_sharing());
        core.on_connection_ended(Some("信令中断".into()));
        let waiting = enrolled(core.projection(t0).main_page);
        assert!(matches!(waiting.phase, EnrolledPhase::Live { .. }));
        assert_eq!(waiting.status, "信令中断 · retrying in 5 s");

        core.on_host_ready();
        assert_eq!(enrolled(core.projection(t0).main_page).status, "");
    }

    #[test]
    fn inbox_file_expands_pill_for_ten_seconds_and_stopping_resets_unattended_mode() {
        let t0 = Instant::now();
        let mut core = sharing(&Settings::default());
        core.toggle_unattended();
        assert!(core.options().unattended);
        assert!(core.start_sharing());

        let idle_unattended = core.projection(t0);
        assert_eq!(
            idle_unattended.rail_dot,
            Some(RailDotTone::SharingUnattendedIdle)
        );
        assert_eq!(
            idle_unattended.pill_window.unwrap().label,
            "Unattended · 60fps"
        );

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

        assert!(core.tick(t0 + FILE_NOTICE_TTL).is_none());
        let collapsed = core.projection(t0 + FILE_NOTICE_TTL).pill_window.unwrap();
        assert_eq!(
            (collapsed.width, collapsed.height),
            (PILL_WIDTH, PILL_HEIGHT)
        );
        assert!(collapsed.file_toast.is_none());
        assert_eq!(core.next_wake_at(t0 + FILE_NOTICE_TTL), None);

        assert_eq!(
            core.on_connection_ended(Some("信令中断".into())),
            Duration::from_secs(5)
        );
        assert_eq!(core.on_connection_ended(None), Duration::from_millis(350));

        let pending_id = core.on_consent_requested("dave".into(), t0);
        let canceled = core.stop_sharing().unwrap();
        assert_eq!((canceled.id, canceled.allow), (pending_id, false));
        assert!(!core.is_active());
        assert!(!core.options().unattended);
        let stopped = core.projection(t0 + FILE_NOTICE_TTL);
        assert!(stopped.pill_window.is_none());
        assert!(stopped.consent_window.is_none());
        assert_eq!(stopped.rail_dot, Some(RailDotTone::Enrolled));
    }

    #[test]
    fn a_restart_resumes_the_saved_choices_and_unattended_mode_ends_with_sharing() {
        let mut settings = Settings {
            unattended: true,
            fps: 120,
            mbps: 30,
            ..Default::default()
        };
        let mut core = sharing(&settings);
        assert!(
            !core.options().unattended,
            "unattended mode came back without sharing"
        );
        assert_eq!((core.options().fps, core.options().mbps), (120, 30));

        core.toggle_unattended();
        assert!(core.start_sharing());
        core.store(&mut settings);
        assert!(settings.share && settings.unattended);
        assert!(sharing(&settings).options().unattended);

        core.stop_sharing();
        core.store(&mut settings);
        assert!(!settings.share && !settings.unattended);
        assert_eq!(settings.fps, 120);
    }
}
