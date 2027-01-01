//! Sharing this machine: pairing, the host connection, and the windows around it.

mod card;
mod core;
mod floating;
mod pill;

pub(crate) use self::{card::half, core::MachineView};

use self::{
    core::HostSharingCore,
    floating::{WindowSlot, close_floating, close_window_handle, open_floating_window_async},
    pill::SharingPillWindow,
};
use crate::{desk::Desk, hub::Action, invitation::Invitation, tray::TrayState};
use gpui::{prelude::*, *};
use raydesk_client::{
    access::{ROTATION_CHECK, RandomPassword, hash_password},
    api::{Machine, Refused, StatusCode, machine_path},
    host::{HostEvent, serve_once},
    settings::Settings,
    transfer::keep_secret,
};
use raydesk_shared::Org;
use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::mpsc;

const PILL_REQUEST: u64 = 0;
/// How long a button says that it copied something.
const COPIED: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Copied {
    Number,
    Invitation,
}

pub(crate) struct Sharing {
    core: HostSharingCore,
    copied: Option<(Copied, Task<()>)>,
    task: Option<Task<()>>,
    wake_timer: Option<Task<()>>,
    scheduled_wake: Option<Instant>,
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
            wake_timer: None,
            scheduled_wake: None,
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

    pub(crate) fn report_sharing(&mut self, problem: String) {
        self.sharing.core.set_status(problem);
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
    pub(crate) fn pair(
        &mut self,
        name: &str,
        code: Option<&str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(user), false) = (self.hub.client().cloned(), self.hub.is_busy()) else {
            return;
        };
        if self.is_locked() {
            return;
        }
        let owned = self.owned_org().map(|org| org.id);
        let (name, code) = (name.trim().to_owned(), code.unwrap_or_default().trim());
        if name.is_empty() || owned.is_none() && code.is_empty() {
            return self.hub.set_status(t!("dialog.incomplete"));
        }
        let code = code.to_owned();
        self.hub.clear_status();
        self.hub.set_busy(true);
        let pair = tokio::spawn(async move {
            let code = match owned {
                Some(org) => user.issue_pairing(org).await?.code,
                None => code,
            };
            user.pair(&name, &code, &machine_path()?).await
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = pair.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                s.hub.set_busy(false);
                match result {
                    Ok(machine) => {
                        s.adopt_machine(machine);
                        // The server has ended the connection that the machine had before.
                        s.share_anew(cx);
                        s.dismiss(w, cx);
                    }
                    Err(e) => s.hub.set_status(e.to_string()),
                }
                cx.notify()
            });
        })
        .detach();
    }

    fn sync_sharing_windows(&mut self, now: Instant, cx: &mut Context<Self>) {
        // The icon in the tray already shows sharing that nobody uses.
        let tray_shown = self.tray_shown;
        let pill = self.sharing.core.pill(now);
        if let Some(pill) = pill.filter(|pill| !tray_shown || !pill.is_idle()) {
            if !self.sharing.pill_window.is_claimed_by(PILL_REQUEST) {
                self.sharing.pill_window.claim(PILL_REQUEST);
                let entity = cx.entity();
                cx.spawn(async move |this, cx| {
                    let handle = open_floating_window_async(
                        pill.title,
                        "raydesk-sharing",
                        (pill.width, pill.height),
                        cx,
                        move |_, cx| SharingPillWindow::new(entity.clone(), cx),
                    )
                    .await;
                    let _ = this.update(cx, |s, cx| {
                        if let Some(orphan) = s.sharing.pill_window.opened(PILL_REQUEST, handle) {
                            close_window_handle(orphan, cx);
                        }
                    });
                })
                .detach();
            }
        } else {
            close_floating(&mut self.sharing.pill_window, cx);
        }

        self.schedule_sharing_wake(now, cx);
    }

    fn schedule_sharing_wake(&mut self, now: Instant, cx: &mut Context<Self>) {
        let Some(deadline) = self.sharing.core.next_wake_at(now) else {
            self.sharing.scheduled_wake = None;
            self.sharing.wake_timer = None;
            return;
        };
        if self.sharing.scheduled_wake == Some(deadline) {
            return;
        }
        self.sharing.scheduled_wake = Some(deadline);
        let delay = deadline.saturating_duration_since(now);
        self.sharing.wake_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |s, cx| {
                let now = Instant::now();
                s.sharing.scheduled_wake = None;
                s.sharing.core.tick(now);
                s.sync_sharing_windows(now, cx);
                cx.notify();
            });
        }));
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
                        _=tx.closed()=>Ok(()),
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
                // A server that has lost its data may get it back, so a machine leaves its
                // organization only when its user says so.
                let removed = |e: &anyhow::Error| Refused::is(e, StatusCode::UNAUTHORIZED);
                if machine.is_free() && result.as_ref().is_err_and(removed) {
                    let _ = this.update(cx, |s, cx| s.replace_machine(&machine, cx));
                    return;
                }
                let Ok(retry) = this.update(cx, |s, cx| {
                    let now = Instant::now();
                    // Single-use passwords change with every caller.
                    s.remember_sharing();
                    let delay = s
                        .sharing
                        .core
                        .on_connection_ended(result.err().map(|e| e.to_string()));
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

    pub(crate) fn stop_sharing_any(&mut self, cx: &mut Context<Self>) {
        self.sharing.core.stop_sharing();
        self.sharing.task = None;
        self.remember_sharing();
        self.sync_sharing_windows(Instant::now(), cx);
        self.activate_main_window(cx);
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
    pub(crate) fn toggle_password(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sharing.core.toggle_password() {
            self.remember_sharing();
        } else {
            self.edit(Action::AccessPassword, w, cx);
        }
    }

    /// Takes a new password for callers and switches it on.
    pub(crate) fn choose_access_password(
        &mut self,
        typed: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match hash_password(typed).map(|hash| self.sharing.core.choose_password(hash)) {
            Ok(true) => {
                self.remember_sharing();
                self.dismiss(w, cx);
            }
            Ok(false) => self.hub.set_status(t!("error.access.in_control")),
            Err(e) => self.hub.set_status(e.to_string()),
        }
    }

    /// Takes this machine out of its organization. It goes on under a new number.
    pub(crate) fn leave_organization(&mut self, w: &mut Window, cx: &mut Context<Self>) {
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
        self.hub.set_busy(true);
        let task = tokio::spawn(async move { machine.unpair(&machine_path()?).await });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                s.hub.set_busy(false);
                match result {
                    Ok(()) => {
                        s.sharing.core.set_machine(None);
                        s.dismiss(w, cx);
                        s.join_server(cx);
                    }
                    Err(e) => {
                        s.hub.set_status(t!("sharing.unpair_failed", reason = e));
                        s.resume_sharing(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
