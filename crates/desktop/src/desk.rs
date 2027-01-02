use crate::{
    field::{Field, Kind},
    frame::{edges, has_own_frame, side_grip, title_bar, window_corner},
    hub::{DesktopHub, Overlay},
    invitation::Invitation,
    pictures::LastPictures,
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
    api::{Refused, Server, StatusCode, User, is_same_server, machine_path},
    settings::{SavedAccount, Settings, pictures_path, settings_path},
};
use std::{rc::Rc, time::Duration};

const RETRY: Duration = Duration::from_secs(10);

/// What the main window shows while no computer is controlled. All but the first belong to the
/// settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Home,
    Sharing,
    Account,
    Program,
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
    /// Why the last call went nowhere.
    pub(crate) refusal: String,
    /// Came with the address of this server, which is not reached yet.
    pub(crate) invited: Option<(Invitation, String)>,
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
        let account = settings.account.clone();
        let (name, secret) = account.map_or_else(Default::default, |a| (a.name, a.password));
        let user = Field::new("auth.username", "auth.username_hint", name, Kind::Text, cx);
        let password = Field::new(
            "auth.password",
            "auth.password_hint",
            secret,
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
            refusal: String::new(),
            invited: None,
            pictures: LastPictures::load(pictures_path().ok()),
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
                            if s.page != Page::Server {
                                s.page = Page::Server;
                                s.fill_in_server(
                                    s.settings.server.clone(),
                                    s.settings.key.clone(),
                                    cx,
                                );
                            }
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

    /// Goes on with the login of an earlier run, or signs in again once it has expired.
    fn resume_login(&mut self, cx: &mut Context<Self>) {
        let (Some(login), false) = (self.settings.login.clone(), self.hub.is_authenticated())
        else {
            return;
        };
        let Ok(server) = Server::new(&self.settings.server) else {
            return;
        };
        let (saved, key) = (self.settings.account.clone(), self.settings.key.clone());
        let expected = Some(login.clone());
        let resumed = tokio::spawn(async move {
            let user = server.resume(login);
            if let Some(profile) = user.current_profile().await? {
                return Ok(Some((user, profile)));
            }
            let Some(saved) = saved else {
                return Ok(None);
            };
            match server.login(&saved.name, &saved.password, &key).await {
                Ok(user) => {
                    let profile = user.profile().await?;
                    Ok(Some((user, profile)))
                }
                Err(e) if Refused::is(&e, StatusCode::UNAUTHORIZED) => Ok(None),
                Err(e) => Err(e),
            }
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok::<_, anyhow::Error>(resumed)) = resumed.await else {
                return;
            };
            let _ = this.update(cx, |s, cx| {
                // Someone signed in by hand or went to another server meanwhile.
                if s.hub.is_authenticated() || s.settings.login != expected {
                    return;
                }
                match resumed {
                    Some((user, profile)) => {
                        // Whoever has to sign in again only types the password.
                        s.user.update(cx, |f, cx| f.set(profile.name.clone(), cx));
                        s.settings.login = Some(user.login());
                        s.hub.sign_in(user, profile);
                        s.keep_settings();
                        s.forget_unlisted(cx);
                    }
                    None => s.forget_account(cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The saved password is not wanted any more, or not good any more.
    fn forget_password(&mut self, cx: &mut Context<Self>) {
        if self.settings.account.take().is_some() {
            self.password.update(cx, |f, cx| f.clear(cx));
            self.keep_settings();
        }
    }

    /// Nobody gets in with what was saved.
    fn forget_account(&mut self, cx: &mut Context<Self>) {
        self.forget_password(cx);
        self.leave_account(cx);
    }

    /// Whoever signs in next gets nothing of what this account could see and reach.
    fn leave_account(&mut self, cx: &mut Context<Self>) {
        self.settings.leave_account();
        self.keep_settings();
        self.forget_pictures(cx);
    }

    pub(crate) fn forget_computer(&mut self, id: i64, cx: &mut Context<Self>) {
        self.settings.recent.retain(|known| known.id != id);
        self.keep_settings();
        self.forget_unlisted(cx);
    }

    /// A computer that the first page does not show any more leaves nothing behind.
    fn forget_unlisted(&mut self, cx: &mut Context<Self>) {
        if let Some(profile) = self.hub.profile() {
            let devices = profile.orgs.iter().flat_map(|org| &org.devices);
            let devices: Vec<_> = devices.map(|device| device.id).collect();
            if self.settings.keep_reachable(&devices) {
                self.keep_settings();
            }
        } else if self.settings.login.is_some() {
            // The account lists its computers once the server has answered.
            return;
        }
        let listed: Vec<_> = self.computers().iter().map(|c| c.device.id).collect();
        for picture in self.pictures.keep_only(&listed) {
            cx.drop_image(picture, None);
        }
    }

    pub(crate) fn toggle_keep_password(&mut self, cx: &mut Context<Self>) {
        self.settings.keep_password = !self.settings.keep_password;
        self.forget_password(cx);
        self.keep_settings();
    }

    /// The account has another password from now on.
    pub(crate) fn password_changed(&mut self, password: &str, cx: &mut Context<Self>) {
        if let Some(account) = &mut self.settings.account {
            password.clone_into(&mut account.password);
            self.password
                .update(cx, |f, cx| f.set(password.to_owned(), cx));
            self.keep_settings();
        }
    }

    fn forget_pictures(&mut self, cx: &mut Context<Self>) {
        for picture in self.pictures.forget_all() {
            cx.drop_image(picture, None);
        }
    }

    pub(crate) fn show_page(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay();
        self.hub.clear_status();
        self.refusal.clear();
        self.page = page;
        if page == Page::Server {
            // Beside the state of the connection stands what is connected, not what someone typed.
            self.fill_in_server(self.settings.server.clone(), self.settings.key.clone(), cx);
        }
        self.page_focus(cx).focus(w, cx);
    }

    fn fill_in_server(&self, address: String, key: String, cx: &mut Context<Self>) {
        self.server.update(cx, |f, cx| f.set(address, cx));
        self.server_key.update(cx, |f, cx| f.set(key, cx));
    }

    /// Where someone who opens the page wants to type.
    pub(crate) fn page_focus(&self, cx: &App) -> FocusHandle {
        let field = match self.page {
            Page::Home => Some(&self.dial),
            // The server has just refused the key.
            Page::Server if !self.hub.status().is_empty() => Some(&self.server_key),
            Page::Server => Some(&self.server),
            Page::Account if !self.hub.is_authenticated() => Some(&self.user),
            Page::Account | Page::Sharing | Page::Program => None,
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
                            s.disconnect(w, cx);
                            s.forget_pictures(cx);
                            for typed in [&s.user, &s.password] {
                                typed.update(cx, |f, cx| f.clear(cx));
                            }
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
                        // The reason stands beside what it is about, even if the page was left.
                        s.fill_in_server(address, key, cx);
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
                let Ok(poll_target) = this.update(cx, |s, cx| {
                    s.clipboard.poll();
                    s.forget_unlisted(cx);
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
                            s.sign_in_again(w, cx);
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
        let asked = url.clone();
        let name = self.user.read(cx).value.trim().to_owned();
        let password = self.password.read(cx).value.clone();
        let key = self.settings.key.clone();
        let registering = self.hub.is_registering();
        let account = SavedAccount {
            name: name.clone(),
            password: password.clone(),
        };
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
                // The login and the password are none of the business of another server.
                let known = &s.settings.server;
                if asked != *known && !is_same_server(&asked, known) {
                    return;
                }
                match result {
                    Ok((user, profile)) => {
                        let saved = s.settings.account.as_ref();
                        let goes_on = saved.is_some_and(|saved| saved.name == account.name);
                        if s.settings.login.is_some() && !goes_on {
                            s.leave_account(cx);
                        }
                        s.settings.login = Some(user.login());
                        s.hub.sign_in(user, profile);
                        s.settings.account = s.settings.keep_password.then_some(account);
                        if s.settings.account.is_none() {
                            s.password.update(cx, |f, cx| f.clear(cx));
                        }
                        s.show_page(Page::Home, w, cx);
                        s.keep_settings();
                    }
                    Err(e) => {
                        let key_refused = Refused::is(&e, StatusCode::FORBIDDEN);
                        if s.settings.account.as_ref() == Some(&account)
                            && Refused::is(&e, StatusCode::UNAUTHORIZED)
                        {
                            s.forget_account(cx);
                        }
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
        self.leave_account(cx);
        self.hub.sign_out("");
        self.show_page(Page::Home, w, cx);
    }

    /// The account has to sign in again, which takes nobody when its password is saved. The reason
    /// stays readable over the password.
    pub(crate) fn sign_in_again(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay();
        self.page = Page::Account;
        if let Some(account) = self.settings.account.clone() {
            self.user.update(cx, |f, cx| f.set(account.name, cx));
            self.password
                .update(cx, |f, cx| f.set(account.password, cx));
            return self.auth(w, cx);
        }
        self.forget_account(cx);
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
            Overlay::Computer(_) => {
                if !e.is_held && k.key == "escape" {
                    self.close_overlay();
                    cx.notify();
                }
                return;
            }
            Overlay::None => {}
        }
        let fields: &[&Entity<Field>] = match self.page {
            Page::Server => &[&self.server, &self.server_key],
            Page::Account if !self.hub.is_authenticated() => &[&self.user, &self.password],
            _ => &[],
        };
        match k.key.as_str() {
            "tab" if !fields.is_empty() => Self::tab(fields, k.modifiers.shift, w, cx),
            "enter" if !e.is_held => match self.page {
                Page::Home => self.dial(w, cx),
                Page::Server => self.choose_server(w, cx),
                Page::Account if !fields.is_empty() => self.auth(w, cx),
                _ => return,
            },
            "escape" if self.page != Page::Home && !self.settings.server.is_empty() => {
                self.show_page(Page::Home, w, cx)
            }
            _ => return,
        }
        cx.notify()
    }

    /// What went wrong, over the page it happened on. Forms and dialogs say it themselves.
    fn notice(&self, cx: &Context<Self>) -> Option<Div> {
        let in_form = match self.page {
            Page::Account => !self.hub.is_authenticated(),
            Page::Server => true,
            _ => false,
        };
        let message = if !self.refusal.is_empty() {
            &self.refusal
        } else if in_form || matches!(self.hub.overlay(), Overlay::Dialog(_)) {
            return None;
        } else {
            self.hub.status()
        };
        (!message.is_empty()).then(|| {
            let bubble = floating("notice")
                .flex_row()
                .items_center()
                .max_w(px(400.))
                .gap(px(8.))
                .py(px(7.))
                .pl(px(12.))
                .pr(px(6.))
                .child(alert("notice-text", message.to_owned()).min_w_0())
                .child(icon_button(
                    "dismiss-notice",
                    t!("dialog.close"),
                    "close",
                    cx,
                    |s, _, _| {
                        s.refusal.clear();
                        s.hub.clear_status();
                    },
                ));
            row()
                .absolute()
                .left_0()
                .w_full()
                .bottom(px(12.))
                .justify_center()
                .child(bubble)
        })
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
        // The desktop draws the frame around the picture only.
        let own_frame = has_own_frame(w) && self.remote.as_ref().is_none_or(Remote::is_waiting);
        let body = if let Some(remote) = &mut self.remote {
            let last = self.pictures.get(remote.device);
            let view = remote.render(w, cx, &mut self.surface, last);
            col()
                .size_full()
                .when(own_frame, |el| el.child(title_bar(cx)))
                .child(div().flex_1().min_h_0().child(view))
                .into_any_element()
        } else {
            let content = match self.page {
                Page::Home => self.home(cx).into_any_element(),
                Page::Sharing => self.sharing_page(cx).into_any_element(),
                Page::Account => self.account_page(cx).into_any_element(),
                Page::Program => self.program_page(cx).into_any_element(),
                Page::Server => self.server_page(cx).into_any_element(),
            };
            let sheet = div()
                .relative()
                .flex_1()
                .min_h_0()
                .m(px(SHEET_GAP))
                .ml_0()
                .when(own_frame, |el| el.mt_0())
                .rounded(px(CORNER))
                .bg(rgb(pal.page))
                .shadow(sheet_edge())
                .child(content)
                .children(self.notice(cx));
            div()
                .flex()
                .size_full()
                .when(own_frame, |el| el.child(side_grip()))
                .child(self.side(cx))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .when(own_frame, |el| el.child(title_bar(cx)))
                        .child(sheet),
                )
                .into_any_element()
        };
        let over = match self.hub.overlay() {
            _ if !idle => None,
            Overlay::None => None,
            Overlay::Computer(_) => Some(deferred(Self::menu_backdrop(cx)).with_priority(90)),
            Overlay::Dialog(dialog) => Some(
                deferred(self.render_dialog(dialog, cx).rounded(window_corner(w)))
                    .with_priority(100),
            ),
        };

        div()
            .size_full()
            .relative()
            .rounded(window_corner(w))
            .bg(rgb(pal.window))
            .text_color(rgb(pal.ink))
            .text_size(px(12.))
            .line_height(relative(1.4))
            .font(ui_font())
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
            .when(own_frame, |el| {
                el.children(edges(w).map(|edges| deferred(edges).with_priority(110)))
            })
    }
}
