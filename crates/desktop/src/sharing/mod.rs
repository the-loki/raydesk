//! Sharing this machine: pairing, the host connection, and the windows around it.

mod core;
mod floating;
mod panel;
mod pill;

pub(crate) use self::core::MachineView;

use self::{
    core::HostSharingCore,
    floating::{WindowSlot, close_window_handle, open_floating_window},
};
use crate::{alarm::Alarm, desk::Desk, hub::Action, invitation::Invitation, tray::TrayState};
use gpui::{prelude::*, *};
use raydesk_client::{
    access::{ROTATION_CHECK, RandomPassword, hash_password},
    api::{Machine, machine_path},
    host::{Ended, HostEvent, serve_once},
    settings::Settings,
    transfer::keep_secret,
};
use raydesk_shared::Org;
use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::mpsc;

/// How long a button says that it copied something.
const COPIED: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Copied {
    Number,
    Invitation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Connection {
    /// Nothing is known yet.
    None,
    Up,
    Lost,
}

pub(crate) struct Sharing {
    core: HostSharingCore,
    copied: Option<(Copied, Task<()>)>,
    task: Option<Task<()>>,
    alarm: Alarm,
    pill_window: WindowSlot<AnyWindowHandle>,
}

impl Sharing {
    pub fn new(settings: &Settings) -> Self {
        let result = machine_path().and_then(|path| {
            if path.try_exists()? {
                Ok(Some(Arc::new(Machine::load(&path)?)))
            } else {
                Ok(None)
            }
        });
        let (machine, status) = match result {
            Ok(machine) => (machine, String::new()),
            Err(e) => (None, e.to_string()),
        };
        Self {
            core: HostSharingCore::new(machine, status, settings),
            copied: None,
            task: None,
            alarm: Alarm::default(),
            pill_window: WindowSlot::default(),
        }
    }

    pub fn is_active(&self) -> bool {
        self.core.is_active()
    }

    /// Whether a server knows this machine, which belongs to nobody.
    pub fn is_free(&self) -> bool {
        self.core.machine().is_some_and(|machine| machine.is_free())
    }

    pub fn number(&self) -> Option<i64> {
        self.core.machine().map(|machine| machine.enrollment.id)
    }

    fn lasting_password(&self) -> Option<RandomPassword> {
        self.core.options().access.lasting()
    }

    pub fn tray_state(&self) -> TrayState {
        self.core.tray_state()
    }

    pub fn view(&self) -> MachineView {
        self.core.view()
    }
}

impl Desk {
    pub(crate) fn refresh_sharing_windows(&mut self, cx: &mut Context<Self>) {
        self.sync_sharing_windows(Instant::now(), cx);
    }

    /// A machine that has just got a number, or one that the server knows better.
    pub(crate) fn adopt_machine(&mut self, machine: Machine) {
        self.sharing.core.set_machine(Some(Arc::new(machine)));
        self.sharing.core.clear_status();
    }

    pub(crate) fn server_unreachable(&mut self, reason: &anyhow::Error) {
        let status = t!("error.server.unreachable", reason = reason : {:#});
        self.sharing.core.on_unreachable(status);
    }

    /// Whether the server answers, as far as this program knows.
    pub(crate) fn connection(&self) -> Connection {
        if self.sharing.core.is_cut_off() {
            Connection::Lost
        } else if self.guest.is_some() {
            Connection::Up
        } else {
            Connection::None
        }
    }

    /// Whoever is in control must not arrange their own return.
    pub(crate) fn is_locked(&mut self) -> bool {
        let locked = self.sharing.view().controller.is_some();
        if locked {
            self.hub.set_status(t!("error.access.in_control"));
        }
        locked
    }

    /// Whether the account can take this machine in.
    pub(crate) fn can_adopt(&self) -> bool {
        self.hub.is_authenticated() && self.sharing.is_free()
    }

    /// Adds this machine to the computers of the account. Only members need a code from an owner.
    pub(crate) fn pair(&mut self, name: &str, code: Option<String>, cx: &mut Context<Self>) {
        let (Some(user), false) = (self.hub.client().cloned(), self.hub.is_busy()) else {
            return;
        };
        if self.is_locked() {
            return;
        }
        let owned = self.owned_org().map(|org| org.id);
        let name = name.trim().to_owned();
        let code = code.unwrap_or_default().trim().to_owned();
        if name.is_empty() || owned.is_none() && code.is_empty() {
            return self.hub.set_status(t!("dialog.incomplete"));
        }
        let work = async move {
            let code = match owned {
                Some(org) => user.issue_pairing(org).await?.code,
                None => code,
            };
            user.pair(&name, &code, &machine_path()?).await
        };
        self.request(work, cx, |s, result, cx| match result {
            Ok(machine) => {
                s.adopt_machine(machine);
                // The server has ended the connection that the machine had before.
                s.share_anew(cx);
                s.close_dialog(&Action::Adopt, cx);
            }
            Err(e) => s.hub.fail(&Action::Adopt, e.to_string()),
        });
    }

    /// Forgets what has been shown for long enough, and opens or closes the small window.
    fn sync_sharing_windows(&mut self, now: Instant, cx: &mut Context<Self>) {
        self.sharing.core.tick(now);
        // The icon in the tray already shows sharing that nobody uses.
        let tray_shown = self.tray_shown;
        let pill = self.sharing.core.pill(now);
        if let Some(pill) = pill.filter(|pill| !tray_shown || !pill.is_idle()) {
            if self.sharing.pill_window.claim() {
                let desk = cx.entity();
                cx.spawn(async move |this, cx| {
                    let window = open_floating_window(desk, pill.height, cx).await;
                    let _ = this.update(cx, |s, cx| {
                        if let Some(orphan) = s.sharing.pill_window.opened(window) {
                            close_window_handle(orphan, cx);
                        }
                    });
                })
                .detach();
            }
        } else if let Some(window) = self.sharing.pill_window.release() {
            close_window_handle(window, cx);
        }
        let next = self.sharing.core.next_wake_at();
        self.sharing.alarm.set(next, cx, |s, cx| {
            s.refresh_sharing_windows(cx);
            cx.notify();
        });
    }

    /// The organization that this machine can join without asking anyone for a code.
    pub(crate) fn owned_org(&self) -> Option<&Org> {
        self.hub.active_org().filter(|org| org.role.is_owner())
    }

    /// Shares this machine again when it was shared as the program ended.
    pub(crate) fn resume_sharing(&mut self, cx: &mut Context<Self>) {
        if self.settings.share {
            self.share(cx);
        }
    }

    pub(crate) fn toggle_sharing(&mut self, cx: &mut Context<Self>) {
        if self.sharing.is_active() {
            self.stop_sharing_any(cx);
        } else {
            self.share(cx);
            self.remember_sharing();
        }
    }

    /// Connects again under what changed while this machine is shared.
    fn share_anew(&mut self, cx: &mut Context<Self>) {
        if self.sharing.is_active() {
            self.sharing.core.stop_sharing();
            self.share(cx);
        }
    }

    pub(crate) fn choose_video(&mut self, fps: u32, mbps: u32, cx: &mut Context<Self>) {
        if self.sharing.core.choose_video(fps, mbps) {
            self.share_anew(cx);
        }
        self.remember_sharing();
    }

    pub(crate) fn choose_single_use(&mut self, on: bool) {
        self.sharing.core.set_single_use(on);
        self.remember_sharing();
    }

    pub(crate) fn remember_sharing(&mut self) {
        let saved = self.settings.clone();
        self.sharing.core.store(&mut self.settings);
        if saved != self.settings
            && let Err(e) = self.save_settings()
        {
            self.sharing
                .core
                .set_status(t!("sharing.save_failed", reason = e : {:#}));
        }
    }

    /// Keeps the random password for the next start, and nothing else.
    pub(crate) fn remember_random(&mut self) {
        let random = self.sharing.lasting_password();
        if self.settings.random != random {
            self.settings.random = random;
            self.keep_settings();
        }
    }

    /// Changes the random password every day, also while no window is open.
    pub(crate) fn rotate_random(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(ROTATION_CHECK).await;
                let rotated = this.update(cx, |s, cx| {
                    if s.sharing.core.rotate_random(SystemTime::now()) {
                        s.remember_random();
                        cx.notify();
                    }
                });
                if rotated.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn share(&mut self, cx: &mut Context<Self>) {
        if !self.sharing.core.start_sharing() {
            return;
        }
        let options = self.sharing.core.options().clone();
        self.sync_sharing_windows(Instant::now(), cx);
        // Sharing goes on while no window is open, so nothing here may depend on one.
        self.sharing.task = Some(cx.spawn(async move |this, cx| {
            loop {
                let (tx, mut rx) = mpsc::unbounded_channel();
                let machine = this.update(cx, |s, _| s.sharing.core.machine().cloned());
                let Ok(Some(machine)) = machine else {
                    return;
                };
                let m = machine.clone();
                let opt = options.clone();
                let connection = tokio::spawn(async move {
                    tokio::select! {
                        biased;
                        _=tx.closed()=>Ok(Ended::Served),
                        result=serve_once(&m,opt,tx.clone())=>result,
                    }
                });
                while let Some(event) = rx.recv().await {
                    if this
                        .update(cx, |s, cx| {
                            let now = Instant::now();
                            match event {
                                HostEvent::Ready(news) => {
                                    s.sharing.core.on_host_ready();
                                    if let Some(machine) = news {
                                        s.learn_machine(machine);
                                    }
                                }
                                HostEvent::Active(user) => {
                                    s.sharing.core.on_session_active(user);
                                }
                                HostEvent::FileReceived { name, bytes, path } => {
                                    s.sharing.core.on_file_received(name, bytes, path, now);
                                }
                            }
                            s.sync_sharing_windows(now, cx);
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                let result = connection.await.unwrap_or_else(|e| Err(e.into()));
                if matches!(result, Ok(Ended::Forgotten)) {
                    let _ = this.update(cx, |s, cx| s.replace_machine(&machine, cx));
                    return;
                }
                let Ok(retry) = this.update(cx, |s, cx| {
                    let now = Instant::now();
                    // Single-use passwords change with every caller.
                    s.remember_sharing();
                    let delay = s.sharing.core.on_connection_ended(result);
                    s.sync_sharing_windows(now, cx);
                    cx.notify();
                    delay
                }) else {
                    return;
                };
                cx.background_executor().timer(retry).await;
            }
        }));
    }

    fn learn_machine(&mut self, machine: Machine) {
        if let Err(e) = machine_path().and_then(|path| machine.store(&path)) {
            self.sharing
                .core
                .set_status(t!("sharing.save_failed", reason = e : {:#}));
        }
        self.sharing.core.set_machine(Some(Arc::new(machine)));
    }

    /// The server has forgotten this machine, which goes on under a new number.
    fn replace_machine(&mut self, removed: &Machine, cx: &mut Context<Self>) {
        self.sharing.core.stop_sharing();
        self.sharing.core.set_machine(None);
        if let Err(e) = machine_path().and_then(|path| removed.clear_local(&path)) {
            self.sharing.core.set_status(e.to_string());
        }
        self.sync_sharing_windows(Instant::now(), cx);
        self.join_server(cx);
        cx.notify();
    }

    /// Stops because someone said so, who may want to see the rest in the main window.
    pub(crate) fn stop_sharing_any(&mut self, cx: &mut Context<Self>) {
        self.end_sharing(cx);
        self.activate_main_window(cx);
    }

    pub(crate) fn end_sharing(&mut self, cx: &mut Context<Self>) {
        self.sharing.core.stop_sharing();
        self.sharing.task = None;
        self.remember_sharing();
        self.sync_sharing_windows(Instant::now(), cx);
        cx.notify();
    }

    fn copy(&mut self, what: Copied, cx: &mut Context<Self>) {
        let view = self.sharing.core.view();
        let (Some(number), Some(machine)) = (view.number, self.sharing.core.machine()) else {
            return;
        };
        let text = match (what, view.random) {
            (Copied::Number, _) => number.to_string(),
            (Copied::Invitation, Some(password)) => {
                // A machine in an organization stays with its server when this program moves on.
                Invitation { number, password }.text(&machine.server)
            }
            (Copied::Invitation, None) => return,
        };
        if let Copied::Invitation = what {
            keep_secret(&text);
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let forget = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED).await;
            let _ = this.update(cx, |s, cx| {
                s.sharing.copied = None;
                cx.notify();
            });
        });
        self.sharing.copied = Some((what, forget));
    }

    /// Switches the password that the user chose, who has to choose one first.
    pub(crate) fn toggle_password(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.sharing.core.toggle_password() {
            self.remember_sharing();
        } else {
            self.edit(Action::AccessPassword, cx);
        }
    }

    /// Takes a new password for callers and switches it on.
    pub(crate) fn choose_access_password(&mut self, typed: &str, cx: &mut Context<Self>) {
        match hash_password(typed).map(|hash| self.sharing.core.choose_password(hash)) {
            Ok(true) => {
                self.remember_sharing();
                self.dismiss(cx);
            }
            Ok(false) => self.hub.set_status(t!("error.access.in_control")),
            Err(e) => self.hub.set_status(e.to_string()),
        }
    }

    /// Takes this machine out of its organization. It goes on under a new number.
    pub(crate) fn leave_organization(&mut self, cx: &mut Context<Self>) {
        let (Some(machine), false) = (self.sharing.core.machine().cloned(), self.hub.is_busy())
        else {
            return;
        };
        if self.is_locked() {
            return;
        }
        self.sharing.core.stop_sharing();
        self.sharing.task = None;
        self.sync_sharing_windows(Instant::now(), cx);
        let work = async move { machine.unpair(&machine_path()?).await };
        self.request(work, cx, |s, result, cx| match result {
            Ok(()) => {
                s.sharing.core.set_machine(None);
                s.close_dialog(&Action::Leave, cx);
                s.join_server(cx);
            }
            Err(e) => {
                let reason = t!("sharing.unpair_failed", reason = e);
                s.hub.fail(&Action::Leave, reason);
                s.resume_sharing(cx);
            }
        });
    }
}
