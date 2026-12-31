use crate::{
    computers::LastPictures,
    field::{Field, Kind},
    hub::{DesktopHub, Overlay},
    invitation::Invitation,
    presence::MainWindow,
    remote::Remote,
    sharing::Sharing,
    surface,
    theme::*,
    tray::Tray,
};
use gpui::{prelude::*, *};
use raydesk_client::{
    api::{Refused, Server, StatusCode, User, is_same_server, machine_path},
    settings::{Settings, settings_path},
};
use std::{rc::Rc, time::Duration};

const RETRY: Duration = Duration::from_secs(10);

/// What the main window shows while no computer is controlled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Home,
    Organization,
    Settings,
    Login,
    Server,
}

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
    pub(crate) user: Entity<Field>,
    pub(crate) password: Entity<Field>,
    pub(crate) settings: Settings,
    /// Inputs of the open dialog.
    pub(crate) overlay_fields: Vec<Entity<Field>>,
    pub(crate) hub: DesktopHub,
    pub(crate) remote: Option<Remote>,
    pub(crate) surface: surface::NativeSurface,
    pub(crate) clipboard: surface::NativeClipboard,
    pub(crate) sharing: Sharing,
    pub(crate) page: Page,
    /// The number or the name of another computer.
    pub(crate) dial: Entity<Field>,
    /// What `dial` held when it was last looked at.
    pub(crate) dialed: String,
    pub(crate) secret: Entity<Field>,
    /// Why the last call went nowhere. Stands where the title of its card is otherwise.
    pub(crate) refusal: String,
    /// Came with the address of a server that is not reached yet.
    pub(crate) invited: Option<Invitation>,
    pub(crate) pictures: LastPictures,
    pub(crate) code_copied: bool,
    /// Calls computers by their number while nobody is signed in.
    pub(crate) guest: Option<User>,
    joining: Option<Task<()>>,
}

impl Desk {
    pub(crate) fn new(platform: Rc<dyn Platform>, tray: Tray, cx: &mut Context<Self>) -> Self {
        let mut hub = DesktopHub::new();
        let saved = settings_path().and_then(|path| Settings::load(&path));
        let readable = saved.is_ok();
        let mut settings = saved.unwrap_or_else(|e| {
            hub.set_status(format!("{e:#}"));
            Settings::default()
        });
        if let Ok(address) = std::env::var("RAYDESK_SERVER") {
            settings.choose_server(address);
        }
        let user = Field::new(
            "auth.username",
            "auth.username_hint",
            String::new(),
            Kind::Text,
            cx,
        );
        let password = Field::new(
            "auth.password",
            "auth.password_hint",
            String::new(),
            Kind::Secret,
            cx,
        );
        let server = Field::new(
            "server.address",
            "server.address_example",
            settings.server.clone(),
            Kind::Text,
            cx,
        );
        let server_key = Field::new(
            "server.key",
            "server.key_hint",
            settings.key.clone(),
            Kind::Secret,
            cx,
        );
        let dial = Field::bare("home.dial", "home.dial_hint", Kind::Text, cx);
        let secret = Field::bare("access.secret", "access.secret_hint", Kind::Secret, cx);
        cx.observe(&dial, |s, _, cx| s.dial_changed(cx)).detach();
        cx.observe(&server, |s, _, cx| s.server_changed(cx))
            .detach();
        let sharing = Sharing::new(&settings);
        Self::rotate_random(cx);
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |s, cx| {
                // What could not be read may still be repaired.
                if readable {
                    s.remember_random();
                }
                s.resume_sharing(cx);
                s.join_server(cx);
            });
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
            password,
            server,
            server_key,
            page: if settings.server.is_empty() {
                Page::Server
            } else {
                Page::Home
            },
            dial,
            dialed: String::new(),
            secret,
            refusal: String::new(),
            invited: None,
            pictures: LastPictures::new(),
            code_copied: false,
            guest: None,
            joining: None,
            settings,
            overlay_fields: Vec::new(),
            hub,
            remote: None,
            surface: Default::default(),
            clipboard: Default::default(),
            sharing,
        }
    }

    /// Makes this program and its computer known to the server, however long that takes.
    pub(crate) fn join_server(&mut self, cx: &mut Context<Self>) {
        let (address, key) = (self.settings.server.clone(), self.settings.key.clone());
        if address.is_empty() {
            return;
        }
        self.joining = Some(cx.spawn(async move |this, cx| {
            loop {
                let (address, key) = (address.clone(), key.clone());
                let joined = tokio::spawn(async move {
                    Server::new(&address)?.join(&key, &machine_path()?).await
                });
                let joined = joined.await.unwrap_or_else(|e| Err(e.into()));
                let done = this.update(cx, |s, cx| {
                    cx.notify();
                    match joined {
                        Ok((guest, machine)) => {
                            s.guest = Some(guest);
                            s.adopt_machine(machine);
                            s.resume_sharing(cx);
                            s.resume_login(cx);
                            true
                        }
                        Err(e) if Refused::is(&e, StatusCode::FORBIDDEN) => {
                            s.page = Page::Server;
                            s.hub.set_status(e.to_string());
                            if let MainWindow::Open(window) = s.main_window {
                                let field = s.page_focus(cx);
                                let _ = cx.update_window(window, |_, w, cx| field.focus(w, cx));
                            }
                            true
                        }
                        Err(e) => {
                            s.report_sharing(
                                t!("error.server.unreachable", reason = e : {:#}).into(),
                            );
                            false
                        }
                    }
                });
                if done.unwrap_or(true) {
                    return;
                }
                cx.background_executor().timer(RETRY).await;
            }
        }));
    }

    /// Goes on with the login of an earlier run.
    fn resume_login(&mut self, cx: &mut Context<Self>) {
        let (Some(login), false) = (self.settings.login.clone(), self.hub.is_authenticated())
        else {
            return;
        };
        let Ok(server) = Server::new(&self.settings.server) else {
            return;
        };
        let user = server.resume(login);
        let profile = tokio::spawn({
            let user = user.clone();
            async move { user.current_profile().await }
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(profile)) = profile.await else {
                return;
            };
            let _ = this.update(cx, |s, cx| {
                match profile {
                    Some(profile) if !s.hub.is_authenticated() => {
                        // Whoever has to sign in again only types the password.
                        s.user.update(cx, |f, cx| f.set(profile.name.clone(), cx));
                        s.hub.sign_in(user, profile);
                    }
                    Some(_) => {}
                    None => s.forget_login(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn forget_login(&mut self) {
        if self.settings.login.take().is_some() {
            self.keep_settings();
        }
    }

    /// Whoever signs in next must not see what was on these computers.
    fn forget_pictures(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        for (_, picture) in self.pictures.drain() {
            cx.drop_image(picture, Some(w));
        }
    }

    pub(crate) fn show_page(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay();
        self.hub.clear_status();
        self.refusal.clear();
        self.page = page;
        self.page_focus(cx).focus(w, cx);
    }

    /// Where someone who opens the page wants to type.
    pub(crate) fn page_focus(&self, cx: &App) -> FocusHandle {
        let field = match self.page {
            Page::Home => Some(&self.dial),
            // The server has just refused the key.
            Page::Server if !self.hub.status().is_empty() => Some(&self.server_key),
            Page::Server => Some(&self.server),
            Page::Login => Some(&self.user),
            Page::Organization | Page::Settings => None,
        };
        field.map_or_else(|| self.focus.clone(), |f| f.read(cx).focus_handle())
    }

    pub(crate) fn choose_server(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_locked() || !self.hub.begin_auth() {
            return;
        }
        let address = self.server.read(cx).value.trim().to_owned();
        let key = self.server_key.read(cx).value.trim().to_owned();
        let task = tokio::spawn({
            let (address, key) = (address.clone(), key.clone());
            async move { Server::new(&address)?.guest(&key).await }
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                s.hub.set_busy(false);
                match result {
                    Ok(_) => {
                        let known = &s.settings.server;
                        if !known.is_empty() && !is_same_server(known, &address) {
                            s.stop_sharing_any(cx);
                            s.forget_pictures(w, cx);
                            s.hub.sign_out("");
                            s.guest = None;
                        }
                        s.settings.choose_server(address);
                        s.settings.key = key;
                        s.page_after_server(w, cx);
                        s.keep_settings();
                        s.join_server(cx);
                    }
                    Err(e) => {
                        let field = if Refused::is(&e, StatusCode::FORBIDDEN) {
                            &s.server_key
                        } else {
                            &s.server
                        };
                        field.read(cx).focus_handle().focus(w, cx);
                        s.hub.set_status(format!("{e:#}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Saves the settings and says so when that fails.
    pub(crate) fn keep_settings(&mut self) {
        if let Err(e) = self.save_settings() {
            self.hub
                .set_status(t!("server.save_failed", reason = e : {:#}));
        }
    }

    /// Keeps the account shown in the window up to date, beginning after a while.
    pub(crate) fn refresh_profile(
        &self,
        mut wait: Duration,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor().timer(wait).await;
                wait = Duration::from_secs(3);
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
                            s.ask_to_sign_in(w, cx);
                        }
                        cx.notify();
                    });
                }
            }
        })
    }

    pub(crate) fn auth(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.hub.begin_auth() {
            return;
        }
        let url = self.settings.server.clone();
        let name = self.user.read(cx).value.trim().to_owned();
        let password = self.password.read(cx).value.clone();
        let key = self.settings.key.clone();
        let registering = self.hub.is_registering();
        self.focus.focus(w, cx);
        let task = tokio::spawn(async move {
            let server = Server::new(&url)?;
            let user = if registering {
                server.register(&name, &password, &key).await?
            } else {
                server.login(&name, &password, &key).await?
            };
            let profile = user.profile().await?;
            Ok::<_, anyhow::Error>((user, profile))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                match result {
                    Ok((user, profile)) => {
                        s.settings.login = Some(user.login());
                        s.hub.sign_in(user, profile);
                        s.password.update(cx, |f, cx| f.clear(cx));
                        s.show_page(Page::Home, w, cx);
                        s.keep_settings();
                    }
                    Err(e) => {
                        let key_refused = Refused::is(&e, StatusCode::FORBIDDEN);
                        if key_refused {
                            s.show_page(Page::Server, w, cx);
                        }
                        s.hub.fail_auth(e.to_string());
                        let field = if key_refused {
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
        if let Some(user) = self.hub.take_client_for_logout() {
            tokio::spawn(DesktopHub::revoke_session(user));
        }
        self.forget_login();
        self.forget_pictures(w, cx);
        self.hub.sign_out("");
        self.show_page(Page::Home, w, cx);
    }

    /// The account has to sign in again. The reason stays readable over the password.
    pub(crate) fn ask_to_sign_in(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.forget_login();
        self.forget_pictures(w, cx);
        self.close_overlay();
        self.page = Page::Login;
        self.password.read(cx).focus_handle().focus(w, cx);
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
        match self.hub.overlay() {
            Overlay::Dialog(_) => {
                if !e.is_held {
                    self.dialog_key(k, w, cx);
                }
                return;
            }
            Overlay::Account | Overlay::Computer(_) => {
                if !e.is_held && k.key == "escape" {
                    self.close_overlay();
                    cx.notify();
                }
                return;
            }
            Overlay::None => {}
        }
        let fields: &[&Entity<Field>] = match self.page {
            Page::Home => &[&self.dial, &self.secret],
            Page::Server => &[&self.server, &self.server_key],
            Page::Login => &[&self.user, &self.password],
            Page::Organization | Page::Settings => &[],
        };
        match k.key.as_str() {
            "tab" if !fields.is_empty() => Self::tab(fields, k.modifiers.shift, w, cx),
            "enter" if !e.is_held => match self.page {
                Page::Home => self.dial(w, cx),
                Page::Server => self.choose_server(w, cx),
                Page::Login => self.auth(w, cx),
                Page::Organization | Page::Settings => return,
            },
            "escape" if self.page != Page::Home && !self.settings.server.is_empty() => {
                self.show_page(Page::Home, w, cx)
            }
            _ => return,
        }
        cx.notify()
    }

    /// Takes the clicks beside an open menu, which only close it.
    fn menu_backdrop(cx: &Context<Self>) -> Div {
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_any_mouse_down(cx.listener(|s, _, _, cx| {
                s.close_overlay();
                cx.notify();
            }))
    }
}

impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = palette();
        let idle = self.remote.is_none();
        let body = if let Some(remote) = &mut self.remote {
            remote.render(w, cx, &mut self.surface).into_any_element()
        } else if self.settings.server.is_empty() {
            self.server_page(cx).into_any_element()
        } else {
            let content = match (self.page, self.hub.profile()) {
                (Page::Organization, Some(profile)) => self.organization_page(profile, cx),
                (Page::Home | Page::Organization, _) => self.home(w, cx),
                (Page::Settings, _) => self.settings_page(cx),
                (Page::Login, _) => self.login(cx),
                (Page::Server, _) => self.server_page(cx),
            };
            div()
                .size_full()
                .flex()
                .child(self.rail(cx))
                .child(content)
                .into_any_element()
        };
        let over = match self.hub.overlay() {
            _ if !idle => None,
            Overlay::None => None,
            Overlay::Account | Overlay::Computer(_) => {
                Some(deferred(Self::menu_backdrop(cx)).with_priority(90))
            }
            Overlay::Dialog(dialog) => {
                Some(deferred(self.render_dialog(dialog, cx)).with_priority(100))
            }
        };

        div()
            .size_full()
            .relative()
            .bg(rgb(pal.page))
            .text_color(rgb(pal.ink))
            .text_size(px(14.))
            .line_height(relative(1.4))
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
            .children(over)
    }
}
