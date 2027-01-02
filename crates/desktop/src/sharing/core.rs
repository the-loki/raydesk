//! What this machine shares and what each sharing window shows, without any window.

use crate::{
    theme::{PILL_EXPANDED_HEIGHT, PILL_HEIGHT},
    tray::TrayState,
    ui::format_bytes,
};
use anyhow::Result;
use raydesk_client::{
    access::Access,
    api::Machine,
    host::{Ended, HostOptions},
    settings::Settings,
};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

const FILE_NOTICE_TTL: Duration = Duration::from_secs(10);
const CLEAN_RECONNECT_DELAY: Duration = Duration::from_millis(350);
const ERROR_RECONNECT_DELAY: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FileToastView {
    pub name: String,
    pub formatted_size: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PillView {
    pub height: f32,
    pub label: String,
    /// Whether someone controls this machine.
    pub controlled: bool,
    pub file_toast: Option<FileToastView>,
}

impl PillView {
    /// Nobody controls this machine and no file has just arrived.
    pub(crate) fn is_idle(&self) -> bool {
        !self.controlled && self.file_toast.is_none()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MachineView {
    /// Missing until a server has given one.
    pub number: Option<i64>,
    /// Empty when the machine belongs to nobody.
    pub organization: String,
    /// The account that connects without a password, unless an older server did not name it.
    pub account: String,
    /// The random password, hidden from whoever is in control, who could use it later.
    pub random: Option<String>,
    pub single_use: bool,
    /// Whether the user has ever chosen a password, and whether it lets callers in now.
    pub has_password: bool,
    pub password_on: bool,
    pub fps: u32,
    pub mbps: u32,
    pub inbox: PathBuf,
    pub status: String,
    pub shared: bool,
    pub controller: Option<String>,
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
    status: String,
    /// Whether the server did not answer the last time.
    cut_off: bool,
    controller: Option<String>,
    recent_file: Option<ReceivedFileNotice>,
}

impl HostSharingCore {
    pub(crate) fn new(machine: Option<Arc<Machine>>, status: String, settings: &Settings) -> Self {
        Self {
            machine,
            options: HostOptions {
                access: Access::new(settings),
                fps: settings.fps,
                mbps: settings.mbps,
                ..Default::default()
            },
            active: false,
            status,
            cut_off: false,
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
        self.options.access.store(settings);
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

    pub(crate) fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
    }

    /// The server answered, or nobody waits for it any more.
    pub(crate) fn clear_status(&mut self) {
        self.status.clear();
        self.cut_off = false;
    }

    pub(crate) fn on_unreachable(&mut self, status: impl Into<String>) {
        self.status = status.into();
        self.cut_off = true;
    }

    pub(crate) fn is_cut_off(&self) -> bool {
        self.cut_off
    }

    /// Whether this machine has to be shared anew for the choice to hold.
    pub(crate) fn choose_video(&mut self, fps: u32, mbps: u32) -> bool {
        if self.controller.is_some() || self.options.fps == fps {
            return false;
        }
        self.options.fps = fps;
        self.options.mbps = mbps;
        self.active
    }

    /// Whoever is in control must not arrange their own return.
    pub(crate) fn renew_random(&mut self) {
        if self.controller.is_none() {
            self.options.access.renew();
        }
    }

    /// Whether the random password had served its day and changed.
    pub(crate) fn rotate_random(&mut self, now: SystemTime) -> bool {
        self.options.access.rotate(now)
    }

    pub(crate) fn set_single_use(&mut self, on: bool) {
        if self.controller.is_none() {
            self.options.access.set_single_use(on);
        }
    }

    /// Whether the password changed.
    pub(crate) fn choose_password(&mut self, hash: String) -> bool {
        let free = self.controller.is_none();
        if free {
            self.options.access.choose(hash);
        }
        free
    }

    /// Whether the password can go on without choosing one first.
    pub(crate) fn toggle_password(&mut self) -> bool {
        let access = &self.options.access;
        if self.controller.is_none() {
            access.switch_chosen(!access.is_chosen_on());
        }
        access.has_chosen()
    }

    pub(crate) fn start_sharing(&mut self) -> bool {
        if self.active || self.machine.is_none() {
            return false;
        }
        self.active = true;
        self.clear_status();
        self.controller = None;
        true
    }

    pub(crate) fn stop_sharing(&mut self) {
        self.active = false;
        self.controller = None;
        self.recent_file = None;
        self.clear_status();
    }

    pub(crate) fn on_host_ready(&mut self) {
        self.controller = None;
        self.clear_status();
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

    /// Returns how long to wait before the machine goes online again.
    pub(crate) fn on_connection_ended(&mut self, ended: Result<Ended>) -> Duration {
        self.controller = None;
        match ended {
            Ok(Ended::Served | Ended::Forgotten) => {
                self.clear_status();
                CLEAN_RECONNECT_DELAY
            }
            Ok(Ended::Failed(reason)) => {
                self.status = t!("sharing.retrying", reason = reason).into();
                ERROR_RECONNECT_DELAY
            }
            Err(reason) => {
                self.on_unreachable(t!("sharing.retrying", reason = reason));
                ERROR_RECONNECT_DELAY
            }
        }
    }

    pub(crate) fn tick(&mut self, now: Instant) {
        self.recent_file.take_if(|f| now >= f.expires_at);
    }

    pub(crate) fn next_wake_at(&self) -> Option<Instant> {
        self.recent_file.as_ref().map(|file| file.expires_at)
    }

    /// The small window over the desktop, while this machine is shared.
    pub(crate) fn pill(&self, now: Instant) -> Option<PillView> {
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
        let label = match &self.controller {
            Some(user) => t!("sharing.controlled", user = user),
            None => t!("home.sharing"),
        };
        let height = if file_toast.is_some() {
            PILL_EXPANDED_HEIGHT
        } else {
            PILL_HEIGHT
        };
        Some(PillView {
            height,
            label: label.into(),
            controlled: self.controller.is_some(),
            file_toast,
        })
    }

    pub(crate) fn view(&self) -> MachineView {
        let known = self.machine.as_ref().map(|machine| &machine.enrollment);
        MachineView {
            number: known.map(|known| known.id),
            organization: known.map_or_else(String::new, |known| known.organization.clone()),
            account: known.map_or_else(String::new, |known| known.account.clone()),
            random: self
                .controller
                .is_none()
                .then(|| self.options.access.random()),
            single_use: self.options.access.is_single_use(),
            has_password: self.options.access.has_chosen(),
            password_on: self.options.access.is_chosen_on(),
            fps: self.options.fps,
            mbps: self.options.mbps,
            inbox: self.options.inbox.clone(),
            status: self.status.clone(),
            shared: self.active,
            controller: self.controller.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FILE_NOTICE_TTL, HostSharingCore};
    use crate::theme::{PILL_EXPANDED_HEIGHT, PILL_HEIGHT};
    use anyhow::anyhow;
    use raydesk_client::{api::Machine, host::Ended, settings::Settings};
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

    #[test]
    fn a_connection_error_stays_visible_while_sharing_waits_to_retry() {
        let mut core = sharing(&Settings::default());
        assert!(core.start_sharing());
        core.on_connection_ended(Err(anyhow!("信令中断")));
        let waiting = core.view();
        assert!(waiting.shared);
        assert_eq!(waiting.status, "信令中断 · retrying in 5 s");
        assert!(core.is_cut_off());

        core.on_host_ready();
        assert_eq!(core.view().status, "");
        assert!(!core.is_cut_off());
        // What cannot be saved says nothing about the server.
        core.set_status("not saved");
        assert!(!core.is_cut_off());
        // Neither does a session that broke.
        core.on_connection_ended(Ok(Ended::Failed(anyhow!("no picture"))));
        assert_eq!(core.view().status, "no picture · retrying in 5 s");
        assert!(!core.is_cut_off());
    }

    #[test]
    fn the_pill_names_the_controller_and_shows_a_received_file_for_ten_seconds() {
        let t0 = Instant::now();
        let mut core = sharing(&Settings::default());
        assert!(core.pill(t0).is_none());

        assert!(core.start_sharing());
        let pill = core.pill(t0).unwrap();
        assert!(pill.is_idle());
        assert_eq!(pill.height, PILL_HEIGHT);
        assert_eq!(pill.label, "Shared");

        core.on_session_active("alice".into());
        core.on_file_received(
            "设计稿.pdf".into(),
            2048,
            PathBuf::from("/tmp/Raydesk/设计稿.pdf"),
            t0,
        );
        assert_eq!(core.next_wake_at(), Some(t0 + FILE_NOTICE_TTL));
        let expanded = core.pill(t0 + Duration::from_secs(3)).unwrap();
        assert_eq!(expanded.height, PILL_EXPANDED_HEIGHT);
        assert!(expanded.controlled);
        assert_eq!(expanded.label, "alice is in control");
        let toast = expanded.file_toast.expect("expanded inbox file toast");
        assert_eq!(toast.name, "设计稿.pdf");
        assert_eq!(toast.formatted_size, "2.0 KiB");

        core.tick(t0 + FILE_NOTICE_TTL);
        let collapsed = core.pill(t0 + FILE_NOTICE_TTL).unwrap();
        assert_eq!(collapsed.height, PILL_HEIGHT);
        assert!(collapsed.file_toast.is_none());
        assert_eq!(core.next_wake_at(), None);

        assert_eq!(
            core.on_connection_ended(Err(anyhow!("信令中断"))),
            Duration::from_secs(5)
        );
        assert_eq!(
            core.on_connection_ended(Ok(Ended::Served)),
            Duration::from_millis(350)
        );

        core.stop_sharing();
        assert!(!core.is_active());
        assert!(core.pill(t0).is_none());
    }

    #[test]
    fn a_restart_resumes_the_switches_and_the_passwords_that_are_not_single_use() {
        let mut settings = Settings::default();
        let mut core = sharing(&settings);
        assert!(!core.choose_video(120, 30));
        assert!(!core.view().password_on && !core.toggle_password());
        assert!(!core.view().password_on, "nobody chose a password yet");
        assert!(core.choose_password("hash".into()));
        assert!(core.start_sharing());
        core.store(&mut settings);
        assert!(settings.share);

        let mut later = sharing(&settings);
        assert_eq!((later.options().fps, later.options().mbps), (120, 30));
        assert_eq!(later.view().random, core.view().random);
        assert!(later.view().password_on);

        assert!(later.toggle_password() && !later.view().password_on);
        later.set_single_use(true);
        assert!(later.start_sharing());
        later.stop_sharing();
        later.store(&mut settings);
        assert!(!settings.share && settings.random.is_none());
        let last = sharing(&settings);
        assert!(last.view().single_use);
        assert!(last.view().has_password && !last.view().password_on);
        assert_ne!(last.view().random, later.view().random);
    }

    #[test]
    fn whoever_is_in_control_neither_sees_nor_changes_what_lets_them_in_again() {
        let mut core = sharing(&Settings::default());
        assert!(core.start_sharing());
        assert!(core.choose_password("hash".into()));
        let random = core.view().random.unwrap();
        core.renew_random();
        let renewed = core.view().random.unwrap();
        assert_ne!(renewed, random);

        core.on_session_active("bob".into());
        assert_eq!(core.view().random, None);
        core.renew_random();
        core.set_single_use(true);
        assert!(!core.choose_video(120, 30));
        core.toggle_password();
        assert!(!core.choose_password("another".into()));
        core.on_connection_ended(Ok(Ended::Served));
        assert_eq!(core.view().random, Some(renewed));
        assert_eq!(core.view().fps, 60);
        assert!(core.choose_video(120, 30) && !core.choose_video(120, 30));
        assert!(!core.view().single_use && core.view().password_on);
    }

    #[test]
    fn a_machine_that_left_its_organization_has_no_number_until_a_server_gives_one() {
        let mut core = sharing(&Settings::default());
        assert_eq!(core.view().number, Some(7));
        core.set_machine(None);
        assert_eq!(
            (core.view().number, core.view().organization),
            (None, String::new())
        );
        assert!(!core.start_sharing());
    }
}
