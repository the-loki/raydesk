use crate::{
    field::Field,
    hub::{DesktopHub, HubTab, Overlay},
    management::RailSection,
    presence::MainWindow,
    remote::Remote,
    sharing::Sharing,
    surface,
    theme::*,
    tray::Tray,
    ui::*,
};
use gpui::{prelude::*, *};
use raydesk_client::{
    api::{Server, ServerKeyRefused},
    settings::{Settings, settings_path},
};
use std::{rc::Rc, time::Duration};

pub(crate) struct Desk {
    pub(crate) platform: Rc<dyn Platform>,
    pub(crate) main_window: MainWindow,
    /// Runs while the main window is open.
    pub(crate) refresh: Option<Task<()>>,
    pub(crate) tray: Tray,
    pub(crate) tray_shown: bool,
    pub(crate) focus: FocusHandle,
    pub(crate) server: Entity<Field>,
    pub(crate) server_key: Entity<Field>,
    pub(crate) server_expanded: bool,
    pub(crate) user: Entity<Field>,
    pub(crate) password: Entity<Field>,
    pub(crate) settings: Settings,
    /// Inputs of the open dialog, or the query of the open palette.
    pub(crate) overlay_fields: Vec<Entity<Field>>,
    pub(crate) hub: DesktopHub,
    pub(crate) remote: Option<Remote>,
    pub(crate) surface: surface::NativeSurface,
    pub(crate) clipboard: surface::NativeClipboard,
    pub(crate) sharing: Sharing,
    pub(crate) view_sharing: bool,
}

impl Desk {
    pub(crate) fn new(platform: Rc<dyn Platform>, tray: Tray, cx: &mut Context<Self>) -> Self {
        let mut hub = DesktopHub::new();
        let settings = settings_path()
            .and_then(|path| Settings::load(&path))
            .unwrap_or_else(|e| {
                hub.set_status(format!("{e:#}"));
                Settings::default()
            });
        let endpoint = std::env::var("RAYDESK_SERVER")
            .ok()
            .or_else(|| Some(settings.server.clone()))
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| "http://127.0.0.1:9120".into());
        let user = Field::new_styled(
            "auth.username",
            "auth.username_hint",
            String::new(),
            false,
            false,
            false,
            cx,
        );
        let sharing = Sharing::new(&settings, cx);
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, Self::resume_sharing);
        })
        .detach();
        Self {
            platform,
            main_window: MainWindow::default(),
            refresh: None,
            tray,
            tray_shown: false,
            focus: cx.focus_handle(),
            user,
            server: Field::new_styled(
                "server.address",
                "server.address_example",
                endpoint,
                false,
                true,
                true,
                cx,
            ),
            server_key: Field::new_styled(
                "server.key",
                "server.key_hint",
                settings.key.clone(),
                true,
                true,
                true,
                cx,
            ),
            server_expanded: false,
            password: Field::new_styled(
                "auth.password",
                "auth.password_hint",
                String::new(),
                true,
                false,
                false,
                cx,
            ),
            settings,
            overlay_fields: Vec::new(),
            hub,
            remote: None,
            surface: Default::default(),
            clipboard: Default::default(),
            sharing,
            view_sharing: false,
        }
    }

    /// Keeps the account shown in the window up to date.
    pub(crate) fn refresh_profile(&self, w: &Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(w, async move |this, cx| {
            loop {
                let Ok(poll_target) = this.update(cx, |s, _| {
                    s.clipboard.poll();
                    s.hub.begin_profile_poll(s.remote.is_some())
                }) else {
                    break;
                };
                if let Some((user, revision)) = poll_target
                    && let Ok(Ok(data)) =
                        tokio::spawn(DesktopHub::fetch_current_profile(user)).await
                {
                    let _ = this.update_in(cx, |s, w, cx| {
                        if s.hub
                            .apply_polled_profile(revision, data, s.remote.is_some())
                        {
                            s.view_sharing = false;
                            s.close_overlay();
                            s.password.read(cx).focus_handle().focus(w, cx);
                        }
                        cx.notify();
                    });
                }
                cx.background_executor().timer(Duration::from_secs(3)).await;
            }
        })
    }

    pub(crate) fn auth(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.hub.begin_auth() {
            return;
        }
        let url = self.server.read(cx).value.trim().to_owned();
        let name = self.user.read(cx).value.trim().to_owned();
        let password = self.password.read(cx).value.clone();
        let key = self.server_key.read(cx).value.trim().to_owned();
        let registering = self.hub.is_registering();
        self.focus.focus(w, cx);
        let task = tokio::spawn({
            let (url, key) = (url.clone(), key.clone());
            async move {
                let server = Server::new(&url)?;
                let user = if registering {
                    server.register(&name, &password, &key).await?
                } else {
                    server.login(&name, &password, &key).await?
                };
                let profile = user.profile().await?;
                Ok::<_, anyhow::Error>((user, profile))
            }
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                match result {
                    Ok((user, profile)) => {
                        s.hub.sign_in(user, profile);
                        s.server_expanded = false;
                        s.settings.server = url;
                        s.settings.key = key;
                        if let Err(e) = s.save_settings() {
                            s.hub
                                .set_status(t!("server.save_failed", reason = e : {:#}));
                        }
                        s.password.update(cx, |f, cx| f.clear(cx));
                        s.focus.focus(w, cx);
                    }
                    Err(e) => {
                        s.hub.fail_auth(e.to_string());
                        let field = if e.is::<ServerKeyRefused>() {
                            s.server_expanded = true;
                            &s.server_key
                        } else {
                            &s.password
                        };
                        field.read(cx).focus_handle().focus(w, cx);
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }

    pub(crate) fn switch_language(&mut self, locale: &str, cx: &mut Context<Self>) {
        rust_i18n::set_locale(locale);
        self.settings.language = Some(locale.to_owned());
        self.hub.clear_status();
        if let Err(e) = self.save_settings() {
            self.hub.set_status(format!("{e:#}"));
        }
        cx.notify();
        cx.refresh_windows();
    }

    pub(crate) fn save_settings(&self) -> anyhow::Result<()> {
        self.settings.save(&settings_path()?)
    }

    pub(crate) fn logout(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.view_sharing = false;
        if let Some(user) = self.hub.take_client_for_logout() {
            tokio::spawn(DesktopHub::revoke_session(user));
        }
        self.close_overlay();
        self.hub.sign_out("");
        self.user.read(cx).focus_handle().focus(w, cx);
    }

    /// Closes whatever covers the hub and drops the inputs that belonged to it.
    pub(crate) fn close_overlay(&mut self) {
        self.hub.close_overlay();
        self.overlay_fields.clear();
    }

    pub(crate) fn tab(
        fields: &[&Entity<Field>],
        reverse: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = fields
            .iter()
            .position(|f| f.read(cx).active(w))
            .unwrap_or(0);
        let next = (here + if reverse { fields.len() - 1 } else { 1 }) % fields.len();
        fields[next].read(cx).focus_handle().focus(w, cx);
        w.prevent_default();
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if self.remote.is_some() {
            return self.session_key(e, w, cx);
        }
        if self.view_sharing && !matches!(self.hub.overlay(), Overlay::Dialog(_)) {
            if !e.is_held {
                if (k.modifiers.control || k.modifiers.platform) && k.key == "k" {
                    self.view_sharing = false;
                    self.open_palette(w, cx);
                    w.prevent_default();
                    cx.notify();
                    return;
                }
                self.sharing_key(k, w, cx)
            }
            return;
        }
        match self.hub.overlay() {
            Overlay::Palette(_) => {
                if !e.is_held {
                    self.palette_key(k, w, cx);
                }
                return;
            }
            Overlay::Dialog(_) => {
                if !e.is_held {
                    self.dialog_key(k, w, cx);
                }
                return;
            }
            Overlay::OrgMenu => {
                if !e.is_held && k.key == "escape" {
                    self.close_overlay();
                    cx.notify();
                    return;
                }
            }
            Overlay::None => {}
        }
        if self.hub.is_authenticated()
            && !e.is_held
            && (k.modifiers.control || k.modifiers.platform)
            && k.key == "k"
        {
            self.open_palette(w, cx);
            w.prevent_default();
            cx.notify();
            return;
        }
        match (self.hub.is_authenticated(), k.key.as_str()) {
            (false, "tab") => {
                let mut fields = Vec::with_capacity(4);
                if self.server_expanded {
                    fields.push(&self.server);
                    fields.push(&self.server_key);
                }
                fields.push(&self.user);
                fields.push(&self.password);
                Self::tab(&fields, k.modifiers.shift, w, cx);
            }
            (false, "enter") => self.auth(w, cx),
            (true, "left" | "right" | "up" | "down")
                if !e.is_held && self.hub.tab() == HubTab::Devices =>
            {
                let cols = if f32::from(w.viewport_size().width) >= 1020.0 {
                    3
                } else {
                    2
                };
                let delta: isize = match k.key.as_str() {
                    "left" => -1,
                    "right" => 1,
                    "up" => -(cols as isize),
                    "down" => cols as isize,
                    _ => 0,
                };
                self.hub.move_device_selection(delta);
                w.prevent_default();
            }
            (true, "enter") if !e.is_held && self.hub.tab() == HubTab::Devices => {
                if let Some(device) = self.hub.request_quick_connect() {
                    self.connect(device, w, cx);
                }
            }
            _ => return,
        }
        cx.notify()
    }
}

impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = palette();
        let signed_in = self.remote.is_none() && self.hub.is_authenticated();
        let body = if let Some(remote) = &mut self.remote {
            remote.render(w, cx, &mut self.surface)
        } else if let Some(p) = self.hub.profile().cloned() {
            if self.view_sharing {
                let owned_org = self.owned_org().map(|org| org.name.as_str());
                let page = self.sharing.render(owned_org, self.hub.is_busy(), cx);
                row()
                    .size_full()
                    .gap(px(0.))
                    .bg(rgb(pal.bg_app))
                    .child(self.render_rail(RailSection::Sharing, &p, pal, cx))
                    .child(div().flex_1().min_w_0().h_full().child(page))
            } else {
                self.devices(&p, w, cx)
            }
        } else {
            self.login(cx)
        }
        .into_any_element();

        let overlay_el = if signed_in {
            match self.hub.overlay().clone() {
                Overlay::None => None,
                Overlay::OrgMenu => Some(deferred(self.render_org_menu(cx)).with_priority(95)),
                Overlay::Dialog(dialog) => {
                    Some(deferred(self.render_dialog(&dialog, cx)).with_priority(100))
                }
                Overlay::Palette(_) => Some(deferred(self.render_palette(cx)).with_priority(110)),
            }
        } else {
            None
        };

        div()
            .size_full()
            .relative()
            .bg(rgb(pal.bg_app))
            .text_color(rgb(pal.text_primary))
            .text_size(px(12.5))
            .font_family(FONT_UI)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_key_up(cx.listener(|s, e: &KeyUpEvent, _, _| {
                if let Some(r) = &mut s.remote {
                    r.key_up(&e.keystroke)
                }
            }))
            .on_modifiers_changed(cx.listener(|s, e: &ModifiersChangedEvent, _, _| {
                if let Some(r) = &mut s.remote {
                    r.modifiers(e.modifiers)
                }
            }))
            .child(body)
            .children(overlay_el)
    }
}
