#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod field;
mod management;
mod remote;
#[cfg(target_os = "linux")]
mod selection;
mod sharing;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "linux")]
mod x11;

use field::Field;
use gpui::{prelude::*, *};
use raydesk_client::api::{Server, User};
use raydesk_shared::Profile;
use remote::Remote;
use std::{borrow::Cow, time::Duration};

const BLUE: u32 = 0x2859e5;
const INK: u32 = 0x142442;
const MUTED: u32 = 0x62718c;
const LINE: u32 = 0xdfe5f0;
const WASH: u32 = 0xf4f7fc;
const WHITE: u32 = 0xffffff;

struct Assets;
impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let bytes: &[u8] = match path {
            "logo.svg" => include_bytes!("../../../web/logo.svg"),
            "desks.svg" => include_bytes!("../../../web/desks.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }
    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(vec![])
    }
}

fn row() -> Div {
    div().flex().items_center().gap_2()
}
fn col() -> Div {
    div().flex().flex_col()
}
fn label(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(14.))
        .text_color(rgb(MUTED))
        .child(text.into())
}
fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(26.))
        .font_weight(FontWeight::BOLD)
        .child(text.into())
}
fn brand() -> Div {
    row().gap_3().child(img("logo.svg").size(px(35.))).child(
        div()
            .text_size(px(24.))
            .font_weight(FontWeight::BOLD)
            .child("Raydesk"),
    )
}

fn button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    primary: bool,
    cx: &Context<Desk>,
    action: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .px_4()
        .h(px(39.))
        .rounded_lg()
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .bg(rgb(if primary { BLUE } else { 0xeaf0ff }))
        .text_color(rgb(if primary { WHITE } else { 0x234cc6 }))
        .hover(move |s| s.bg(rgb(if primary { 0x1b46c2 } else { 0xdbe6ff })))
        .child(text.into())
        .on_click(cx.listener(move |s, _, w, cx| {
            action(s, w, cx);
            cx.notify()
        }))
}

struct Desk {
    focus: FocusHandle,
    server: Entity<Field>,
    user: Entity<Field>,
    password: Entity<Field>,
    signup: Entity<Field>,
    registering: bool,
    busy: bool,
    status: String,
    account: Option<(User, Profile)>,
    org: usize,
    management: bool,
    dialog: Option<management::Dialog>,
    revision: u64,
    remote: Option<Remote>,
    #[cfg(target_os = "linux")]
    video: Option<Box<dyn remote::Output>>,
    #[cfg(target_os = "linux")]
    selection: Option<selection::Selection>,
    sharing: Option<sharing::Sharing>,
}

impl Desk {
    fn new(w: &mut Window, cx: &mut Context<Self>, _platform: std::rc::Rc<dyn Platform>) -> Self {
        let endpoint =
            std::env::var("RAYDESK_SERVER").unwrap_or_else(|_| "http://127.0.0.1:9120".into());
        let user = Field::new("用户名", String::new(), false, cx);
        user.read(cx).focus_handle().focus(w, cx);
        cx.observe_window_activation(w, |s, w, cx| {
            if !w.is_window_active()
                && let Some(remote) = &mut s.remote
            {
                remote.reset()
            }
            cx.notify()
        })
        .detach();
        cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let Ok(account) = this.update(cx, |s, _| {
                    #[cfg(target_os = "linux")]
                    if let Some(selection) = &mut s.selection {
                        selection.dispatch();
                    }
                    if s.busy || s.remote.is_some() || s.dialog.is_some() {
                        return None;
                    }
                    s.account
                        .as_ref()
                        .map(|(user, _)| (user.clone(), s.revision))
                }) else {
                    break;
                };
                if let Some((user, revision)) = account
                    && let Ok(Ok(data)) =
                        tokio::spawn(async move { user.current_profile().await }).await
                {
                    let _ = this.update_in(cx, |s, w, cx| {
                        if s.revision == revision {
                            if let Some(data) = data {
                                s.update_profile(data, None);
                            } else if !s.busy && s.sharing.is_none() && s.remote.is_none() {
                                s.signed_out("登录已失效，请重新登录", w, cx);
                            }
                            cx.notify()
                        }
                    });
                }
            }
        })
        .detach();
        Self {
            focus: cx.focus_handle(),
            user,
            server: Field::new("服务器地址", endpoint, false, cx),
            password: Field::new("密码", String::new(), true, cx),
            signup: Field::new("注册密钥（服务端启用时填写）", String::new(), true, cx),
            registering: false,
            busy: false,
            status: String::new(),
            account: None,
            org: 0,
            management: false,
            dialog: None,
            revision: 0,
            remote: None,
            #[cfg(target_os = "linux")]
            video: None,
            #[cfg(target_os = "linux")]
            selection: selection::Selection::new(w, _platform).ok().flatten(),
            sharing: None,
        }
    }

    fn auth(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let url = self.server.read(cx).value.clone();
        let name = self.user.read(cx).value.trim().to_owned();
        let password = self.password.read(cx).value.clone();
        let key = self.registering.then(|| self.signup.read(cx).value.clone());
        self.busy = true;
        self.status.clear();
        self.focus.focus(w, cx);
        let task = tokio::spawn(async move {
            let user = Server::new(&url)?
                .auth(&name, &password, key.as_deref())
                .await?;
            let profile = user.profile().await?;
            Ok::<_, anyhow::Error>((user, profile))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                s.busy = false;
                match result {
                    Ok(pair) => {
                        s.account = Some(pair);
                        s.password.update(cx, |f, cx| f.clear(cx));
                        s.signup.update(cx, |f, cx| f.clear(cx));
                        s.focus.focus(w, cx);
                    }
                    Err(e) => {
                        s.status = e.to_string();
                        s.password.read(cx).focus_handle().focus(w, cx)
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }

    fn logout(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((user, _)) = self.account.take() {
            tokio::spawn(async move {
                let _ = user.logout().await;
            });
        }
        self.signed_out("", w, cx);
    }

    fn signed_out(&mut self, message: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.account = None;
        self.status = message.into();
        self.org = 0;
        self.management = false;
        self.dialog = None;
        self.revision += 1;
        self.registering = false;
        let focus = if message.is_empty() {
            &self.user
        } else {
            &self.password
        };
        focus.read(cx).focus_handle().focus(w, cx);
    }

    fn tab(fields: &[&Entity<Field>], reverse: bool, w: &mut Window, cx: &mut Context<Self>) {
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
        if let Some(remote) = &mut self.remote {
            if k.modifiers.control
                && ((k.modifiers.alt && k.key == "escape")
                    || (k.modifiers.shift && !k.modifiers.alt && k.key == "f12"))
            {
                self.disconnect(w, cx);
            } else if remote.local_paste(k) {
                if !e.is_held {
                    self.push_clipboard(true);
                    cx.notify()
                }
            } else {
                remote.key(k, true);
            }
            return;
        }
        if self.sharing.is_some() {
            if !e.is_held {
                self.sharing_key(k, w, cx)
            }
            return;
        }
        if self.dialog.is_some() {
            if !e.is_held {
                self.dialog_key(k, w, cx)
            }
            return;
        }
        match (&self.account, k.key.as_str()) {
            (None, "tab") => {
                let mut fields = vec![&self.server, &self.user, &self.password];
                if self.registering {
                    fields.push(&self.signup)
                }
                Self::tab(&fields, k.modifiers.shift, w, cx);
            }
            (None, "enter") => self.auth(w, cx),
            (Some((_, p)), "enter") if !e.is_held && !self.management => {
                if let Some(device) =
                    p.orgs
                        .get(self.org)
                        .and_then(|o| match o.devices.as_slice() {
                            // A single saved machine can be back before the next status poll.
                            [only] => Some(only),
                            devices => devices.iter().find(|d| d.online),
                        })
                {
                    self.connect(device.clone(), w, cx)
                }
            }
            _ => return,
        }
        cx.notify()
    }

    fn login(&self, cx: &Context<Self>) -> Div {
        let sign = self.registering;
        let art = col()
            .bg(rgb(0x16295e))
            .text_color(white())
            .w(relative(0.46))
            .h_full()
            .px_8()
            .py_10()
            .justify_between()
            .child(brand())
            .child(
                img("desks.svg")
                    .w_full()
                    .h(px(375.))
                    .min_h_0()
                    .object_fit(ObjectFit::Contain),
            )
            .child(
                col()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(21.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("连接你的工作空间"),
                    )
                    .child(
                        div()
                            .text_color(rgb(0xc6d6ff))
                            .text_size(px(14.))
                            .child("远程控制   ·   文件传输   ·   剪贴板共享"),
                    ),
            );
        let form = col()
            .w(px(342.))
            .gap_4()
            .child(heading(if sign { "创建账号" } else { "欢迎回来" }))
            .child(label(if sign {
                "使用至少 12 位密码保护你的设备"
            } else {
                "登录 Raydesk，访问已保存的设备"
            }))
            .child(self.server.clone())
            .child(self.user.clone())
            .child(self.password.clone())
            .when(sign, |el| el.child(self.signup.clone()))
            .when(!self.status.is_empty(), |el| {
                el.child(
                    div()
                        .text_sm()
                        .text_color(rgb(0xbb3344))
                        .child(self.status.clone()),
                )
            })
            .child(
                button(
                    "auth",
                    if self.busy {
                        "正在连接…"
                    } else if sign {
                        "创建账号"
                    } else {
                        "登录"
                    },
                    true,
                    cx,
                    Self::auth,
                )
                .h(px(46.)),
            )
            .child(
                button(
                    "switch",
                    if sign {
                        "已有账号，返回登录"
                    } else {
                        "注册账号"
                    },
                    false,
                    cx,
                    |s, _, _| {
                        if !s.busy {
                            s.registering = !s.registering;
                            s.status.clear()
                        }
                    },
                )
                .bg(white()),
            );
        row().size_full().child(art).child(
            col()
                .relative()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .child(form)
                .child(div().absolute().top_6().right_8().child(button(
                    "host",
                    "本机共享",
                    false,
                    cx,
                    Self::open_sharing,
                ))),
        )
    }
}

impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if let Some(remote) = &mut self.remote {
            remote.render(
                w,
                cx,
                #[cfg(target_os = "linux")]
                &mut self.video,
            )
        } else if let Some(share) = &self.sharing {
            share.render(&self.server, self.busy, cx)
        } else if let Some(dialog) = &self.dialog {
            dialog.render(&self.status, self.busy, cx)
        } else if let Some((_, p)) = &self.account {
            self.devices(p, cx)
        } else {
            self.login(cx)
        };
        div()
            .size_full()
            .bg(white())
            .text_color(rgb(INK))
            .text_size(px(15.))
            .font_family(if cfg!(windows) {
                "Microsoft YaHei UI"
            } else {
                "Noto Sans CJK SC"
            })
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_key_up(cx.listener(|s, e: &KeyUpEvent, _, _| {
                if let Some(r) = &mut s.remote {
                    r.key(&e.keystroke, false)
                }
            }))
            .on_modifiers_changed(cx.listener(|s, e: &ModifiersChangedEvent, _, _| {
                if let Some(r) = &mut s.remote {
                    r.modifiers(e.modifiers)
                }
            }))
            .child(body)
    }
}

struct Diagnostics;
impl log::Log for Diagnostics {
    fn enabled(&self, meta: &log::Metadata) -> bool {
        ["gpui", "wgpu", "raydesk"]
            .iter()
            .any(|prefix| meta.target().starts_with(prefix))
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            eprintln!("{} {}", r.target(), r.args())
        }
    }
    fn flush(&self) {}
}

fn main() {
    // SAFETY: the runtime and desktop have not been started yet.
    unsafe { raydesk_client::configure_video_memory() };
    if std::env::var_os("RAYDESK_RENDER_LOG").is_some() {
        let _ = log::set_logger(&Diagnostics);
        log::set_max_level(log::LevelFilter::Info);
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let _guard = runtime.enter();
    let platform = gpui_platform::current_platform(false);
    Application::with_platform(platform.clone())
        .with_assets(Assets)
        .run(move |cx| {
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let bounds = Bounds::centered(None, size(px(1040.), px(712.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(800.), px(650.))),
                app_id: Some("org.raydesk.Raydesk".into()),
                ..Default::default()
            };
            cx.open_window(options, move |w, cx| {
                w.set_window_title("Raydesk");
                cx.new(|cx| Desk::new(w, cx, platform))
            })
            .detach_and_log_err(cx);
            cx.activate(true)
        });
    drop(_guard);
    runtime.shutdown_timeout(Duration::from_secs(2));
}
