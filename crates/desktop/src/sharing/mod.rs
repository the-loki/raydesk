//! Sharing this machine: pairing, the host connection, and the windows around it.

mod consent;
mod core;
mod floating;
mod page;
mod pill;
mod studio;

use self::{
    consent::ConsentCardWindow,
    core::{ConsentDecision, HostSharingCore, RailDotTone},
    floating::{
        FloatingAnchor, WindowSlot, close_floating, close_window_handle, open_floating_window_async,
    },
    pill::SharingPillWindow,
};
use crate::{desk::Desk, field::Field, theme::Palette, tray::TrayState};
use gpui::{prelude::*, *};
use raydesk_client::{
    api::{Machine, machine_path},
    host::{HostEvent, serve_once},
    settings::Settings,
};
use raydesk_shared::Org;
use std::{sync::Arc, time::Instant};
use tokio::sync::{mpsc, oneshot};

const PILL_REQUEST: u64 = 0;

pub(crate) struct Sharing {
    name: Entity<Field>,
    code: Entity<Field>,
    core: HostSharingCore,
    pending_reply: Option<(u64, oneshot::Sender<bool>)>,
    task: Option<Task<()>>,
    wake_timer: Option<Task<()>>,
    scheduled_wake: Option<Instant>,
    pill_window: WindowSlot<AnyWindowHandle>,
    consent_window: WindowSlot<AnyWindowHandle>,
}

impl Sharing {
    pub fn new(settings: &Settings, cx: &mut Context<Desk>) -> Self {
        let name = Field::new_styled(
            "sharing.name",
            "sharing.name_example",
            String::new(),
            false,
            false,
            false,
            cx,
        );
        let code = Field::new_styled(
            "code.pairing",
            "code.pairing_hint",
            String::new(),
            false,
            true,
            false,
            cx,
        );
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
            name,
            code,
            core: HostSharingCore::new(machine, status, settings),
            pending_reply: None,
            task: None,
            wake_timer: None,
            scheduled_wake: None,
            pill_window: WindowSlot::default(),
            consent_window: WindowSlot::default(),
        }
    }

    pub fn is_active(&self) -> bool {
        self.core.is_active()
    }

    pub fn tray_state(&self) -> TrayState {
        self.core.tray_state()
    }

    pub fn rail_dot(&self, pal: &Palette) -> Option<u32> {
        match self.core.projection(Instant::now()).rail_dot {
            Some(RailDotTone::SharingUnattendedIdle) => Some(pal.status_warn_fg),
            Some(RailDotTone::SharingOnline) => Some(pal.status_online_fg),
            Some(RailDotTone::Enrolled) => Some(pal.ring_focus),
            None => None,
        }
    }

    fn deliver_decision(&mut self, decision: ConsentDecision) {
        if self
            .pending_reply
            .as_ref()
            .is_some_and(|(id, _)| *id == decision.id)
            && let Some((_, reply)) = self.pending_reply.take()
        {
            let _ = reply.send(decision.allow);
        }
    }
}

impl Desk {
    pub(crate) fn sharing_window_closed(&mut self, closed: WindowId, cx: &mut Context<Self>) {
        let card = &mut self.sharing.consent_window;
        if card.forget(|w| w.window_id() == closed) {
            cx.notify();
        }
    }

    pub(crate) fn refresh_sharing_windows(&mut self, cx: &mut Context<Self>) {
        self.sync_sharing_windows(Instant::now(), cx);
    }

    pub(crate) fn focus_consent_window(&self, cx: &mut App) {
        if let Some(&handle) = self.sharing.consent_window.window() {
            let _ = cx.update_window(handle, |_, w, _| {
                w.activate_window();
            });
        }
    }

    pub(super) fn open_sharing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hub.is_busy() {
            return;
        }
        self.close_overlay();
        if self.sharing.core.machine().is_none() && !self.sharing.is_active() {
            let loaded = machine_path().and_then(|path| {
                if path.try_exists()? {
                    Ok(Some(Arc::new(Machine::load(&path)?)))
                } else {
                    Ok(None)
                }
            });
            if let Ok(Some(m)) = loaded {
                self.sharing.core.set_machine(Some(m));
            }
        }
        self.view_sharing = true;
        if self.sharing.core.machine().is_none() {
            self.sharing.name.read(cx).focus_handle().focus(w, cx);
        } else {
            self.focus.focus(w, cx);
        }
        if let Some(&pill) = self.sharing.pill_window.window() {
            let _ = cx.update_window(pill, |_, pw, _| pw.activate_window());
        }
    }

    fn leave_sharing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hub.is_busy() {
            return;
        }
        self.view_sharing = false;
        self.focus.focus(w, cx);
    }

    pub(super) fn sharing_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        if self.hub.is_busy() {
            return;
        }
        if self.sharing.core.has_pending_consent() && self.decide_consent_key(&k.key, cx) {
            return;
        }
        match k.key.as_str() {
            "escape" if self.sharing.is_active() => self.stop_sharing(w, cx),
            "escape" if self.sharing.core.is_confirming_remove() => {
                self.sharing.core.set_confirm_remove(false);
            }
            "escape" => self.leave_sharing(w, cx),
            "tab" if self.sharing.core.machine().is_none() => {
                let mut fields = vec![&self.sharing.name];
                if self.owned_org().is_none() {
                    fields.push(&self.sharing.code);
                }
                Self::tab(&fields, k.modifiers.shift, w, cx);
            }
            "enter" if self.sharing.core.machine().is_none() => self.pair(w, cx),
            "enter" if !self.sharing.is_active() && !self.sharing.core.is_confirming_remove() => {
                self.start_sharing(w, cx)
            }
            _ => return,
        }
        cx.notify();
    }

    fn pair(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hub.is_busy() || self.sharing.core.machine().is_some() {
            return;
        }
        let Some(user) = self.hub.client().cloned() else {
            return;
        };
        let owned = self.owned_org().map(|org| org.id);
        let name = self.sharing.name.read(cx).value.trim().to_owned();
        let code = self.sharing.code.read(cx).value.trim().to_owned();
        if name.is_empty() || owned.is_none() && code.is_empty() {
            self.sharing.core.set_status(if owned.is_some() {
                t!("sharing.name_missing")
            } else {
                t!("sharing.name_or_code_missing")
            });
            return;
        }
        self.focus.focus(w, cx);
        self.hub.set_busy(true);
        let pair = tokio::spawn(async move {
            let code = match owned {
                Some(org) => user.issue_pairing(org).await?.code,
                None => code,
            };
            user.server().pair(&name, &code, &machine_path()?).await
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = pair.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                s.hub.set_busy(false);
                match result {
                    Ok(machine) => {
                        s.sharing.code.update(cx, |f, cx| f.clear(cx));
                        s.sharing.core.set_machine(Some(Arc::new(machine)));
                        s.sharing.core.clear_status();
                        s.focus.focus(w, cx);
                    }
                    Err(e) => {
                        s.sharing.core.set_status(e.to_string());
                        let field = if owned.is_some() {
                            &s.sharing.name
                        } else {
                            &s.sharing.code
                        };
                        field.read(cx).focus_handle().focus(w, cx);
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }

    fn sync_sharing_windows(&mut self, now: Instant, cx: &mut Context<Self>) {
        let proj = self.sharing.core.projection(now);

        // The icon in the tray already shows sharing that nobody uses.
        let tray_shown = self.tray_shown;
        if let Some(pill) = proj
            .pill_window
            .filter(|pill| !tray_shown || !pill.is_idle())
        {
            if !self.sharing.pill_window.is_claimed_by(PILL_REQUEST) {
                self.sharing.pill_window.claim(PILL_REQUEST);
                let entity = cx.entity();
                cx.spawn(async move |this, cx| {
                    let handle = open_floating_window_async(
                        pill.title,
                        "raydesk-sharing",
                        (pill.width, pill.height),
                        FloatingAnchor::TopRight {
                            top: 12.,
                            right: 12.,
                        },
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

        if let Some(consent) = proj.consent_window {
            let req_id = consent.id;
            if !self.sharing.consent_window.is_claimed_by(req_id) {
                close_floating(&mut self.sharing.consent_window, cx);
                self.sharing.consent_window.claim(req_id);
                let entity = cx.entity();
                cx.spawn(async move |this, cx| {
                    let handle = open_floating_window_async(
                        consent.title,
                        "raydesk-consent",
                        (consent.width, consent.height),
                        FloatingAnchor::BottomRight {
                            bottom: 16.,
                            right: 16.,
                        },
                        cx,
                        move |w, cx| ConsentCardWindow::new(entity.clone(), w, cx),
                    )
                    .await;
                    let _ = this.update(cx, |s, cx| {
                        if let Some(orphan) = s.sharing.consent_window.opened(req_id, handle) {
                            close_window_handle(orphan, cx);
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        } else {
            close_floating(&mut self.sharing.consent_window, cx);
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
                if let Some(decision) = s.sharing.core.tick(now) {
                    s.sharing.deliver_decision(decision);
                }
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

    fn start_sharing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hub.is_busy() {
            return;
        }
        self.focus.focus(w, cx);
        self.share(cx);
        self.remember_sharing();
    }

    pub(crate) fn toggle_sharing(&mut self, cx: &mut Context<Self>) {
        if self.sharing.is_active() {
            self.stop_sharing_any(cx);
        } else {
            self.share(cx);
            self.remember_sharing();
        }
    }

    fn remember_sharing(&mut self) {
        let core = &self.sharing.core;
        core.store(&mut self.settings);
        if let Err(e) = self.save_settings() {
            self.sharing
                .core
                .set_status(t!("sharing.save_failed", reason = e : {:#}));
        }
    }

    fn share(&mut self, cx: &mut Context<Self>) {
        if !self.sharing.core.start_sharing() {
            return;
        }
        let Some(machine) = self.sharing.core.machine().cloned() else {
            return;
        };
        let options = self.sharing.core.options().clone();
        self.sync_sharing_windows(Instant::now(), cx);
        // Sharing goes on while no window is open, so nothing here may depend on one.
        self.sharing.task = Some(cx.spawn(async move |this, cx| {
            loop {
                let (tx, mut rx) = mpsc::unbounded_channel();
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
                                HostEvent::Ready => {
                                    s.sharing.core.on_host_ready();
                                }
                                HostEvent::Request { user, reply } => {
                                    let id = s.sharing.core.on_consent_requested(user, now);
                                    s.sharing.pending_reply = Some((id, reply));
                                }
                                HostEvent::Active(user) => {
                                    s.sharing.pending_reply = None;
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
                let Ok(retry) = this.update(cx, |s, cx| {
                    let now = Instant::now();
                    s.sharing.pending_reply = None;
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

    pub(crate) fn stop_sharing_any(&mut self, cx: &mut Context<Self>) {
        if let Some(decision) = self.sharing.core.stop_sharing() {
            self.sharing.deliver_decision(decision);
        }
        self.sharing.pending_reply = None;
        self.sharing.task = None;
        self.remember_sharing();
        self.sync_sharing_windows(Instant::now(), cx);
        self.activate_main_window(cx);
        cx.notify();
    }

    fn stop_sharing(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.stop_sharing_any(cx);
    }

    pub(crate) fn decide_consent_click(&mut self, allow: bool, cx: &mut Context<Self>) {
        if let Some(decision) = self.sharing.core.decide_click(allow) {
            self.sharing.deliver_decision(decision);
            self.sync_sharing_windows(Instant::now(), cx);
            self.activate_main_window(cx);
            cx.notify();
        }
    }

    pub(crate) fn decide_consent_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let now = Instant::now();
        if let Some(decision) = self.sharing.core.decide_key(key, now) {
            self.sharing.deliver_decision(decision);
            self.sync_sharing_windows(now, cx);
            self.activate_main_window(cx);
            cx.notify();
            true
        } else {
            false
        }
    }

    fn remove_pairing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sharing.is_active() || self.hub.is_busy() {
            return;
        }
        if !self.sharing.core.is_confirming_remove() {
            self.sharing.core.set_confirm_remove(true);
            return;
        }
        let Some(machine) = self.sharing.core.machine().cloned() else {
            return;
        };
        self.hub.set_busy(true);
        self.sharing.core.clear_status();
        let task = tokio::spawn(async move { machine.unpair(&machine_path()?).await });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                s.hub.set_busy(false);
                let err = result.err().map(|e| e.to_string());
                let unpaired = err.is_none();
                s.sharing.core.finish_unpair(err);
                s.remember_sharing();
                if unpaired {
                    s.sharing.name.read(cx).focus_handle().focus(w, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}
