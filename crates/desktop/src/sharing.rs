use super::*;
use raydesk_client::{
    api::{Machine, machine_path},
    host::{HostEvent, HostOptions, serve_once},
};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

pub(super) struct Sharing {
    name: Entity<Field>,
    code: Entity<Field>,
    machine: Option<Arc<Machine>>,
    options: HostOptions,
    status: String,
    task: Option<Task<()>>,
    pending: Option<oneshot::Sender<bool>>,
    confirm_remove: bool,
}

impl Desk {
    pub(super) fn open_sharing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let name = Field::new("本机名称", String::new(), false, cx);
        let code = Field::new("一次性配对码", String::new(), true, cx);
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
        if machine.is_none() {
            name.read(cx).focus_handle().focus(w, cx);
        } else {
            self.focus.focus(w, cx);
        }
        self.sharing = Some(Sharing {
            name,
            code,
            machine,
            options: HostOptions::default(),
            status,
            task: None,
            pending: None,
            confirm_remove: false,
        });
    }

    fn leave_sharing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.sharing.as_ref().is_some_and(|s| s.task.is_some()) {
            return;
        }
        self.sharing = None;
        if self.account.is_some() {
            self.focus.focus(w, cx)
        } else {
            self.user.read(cx).focus_handle().focus(w, cx)
        }
    }

    pub(super) fn sharing_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        let Some(share) = &mut self.sharing else {
            return;
        };
        if self.busy {
            return;
        }
        match k.key.as_str() {
            "escape" if share.pending.is_some() => self.decide(false),
            "escape" if share.task.is_some() => self.stop_sharing(w, cx),
            "escape" if share.confirm_remove => share.confirm_remove = false,
            "escape" => self.leave_sharing(w, cx),
            "tab" if share.machine.is_none() => {
                let fields = [&self.server, &share.name, &share.code];
                let n = fields
                    .iter()
                    .position(|f| f.read(cx).active(w))
                    .unwrap_or(0);
                fields[(n + if k.modifiers.shift { 2 } else { 1 }) % 3]
                    .read(cx)
                    .focus_handle()
                    .focus(w, cx);
                w.prevent_default();
            }
            "enter" if share.machine.is_none() => self.pair(w, cx),
            "enter" if share.task.is_none() && !share.confirm_remove => self.start_sharing(w, cx),
            _ => return,
        }
        cx.notify()
    }

    fn pair(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(share) = self.sharing.as_mut() else {
            return;
        };
        if self.busy || share.machine.is_some() {
            return;
        }
        let server = self.server.read(cx).value.trim().to_owned();
        let name = share.name.read(cx).value.trim().to_owned();
        let code = share.code.read(cx).value.trim().to_owned();
        if name.is_empty() || code.is_empty() {
            share.status = "请填写本机名称和一次性配对码".into();
            return;
        }
        self.focus.focus(w, cx);
        self.busy = true;
        let pair = tokio::spawn(async move {
            Server::new(&server)?
                .pair(&name, &code, &machine_path()?)
                .await
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = pair.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                s.busy = false;
                if let Some(share) = &mut s.sharing {
                    match result {
                        Ok(machine) => {
                            share.code.update(cx, |f, cx| f.clear(cx));
                            share.machine = Some(Arc::new(machine));
                            share.status = "本机已登记，开始共享后才能连接。".into();
                            s.focus.focus(w, cx);
                        }
                        Err(e) => {
                            share.status = e.to_string();
                            share.code.read(cx).focus_handle().focus(w, cx);
                        }
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }

    fn start_sharing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(share) = &mut self.sharing else {
            return;
        };
        if self.busy || share.task.is_some() || share.confirm_remove {
            return;
        }
        let Some(machine) = share.machine.clone() else {
            return;
        };
        let options = share.options.clone();
        self.focus.focus(w, cx);
        share.status = "正在连接服务器…".into();
        share.task = Some(cx.spawn_in(w, async move |this, cx| {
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
                        .update_in(cx, |s, w, cx| {
                            let Some(host) = &mut s.sharing else { return };
                            match event {
                                HostEvent::Ready => host.status = "已上线，等待连接".into(),
                                HostEvent::Request { user, reply } => {
                                    host.status = format!("「{user}」请求控制本机");
                                    host.pending = Some(reply);
                                    w.activate_window();
                                }
                                HostEvent::Active(user) => {
                                    host.status = format!("正在与「{user}」共享桌面");
                                }
                                HostEvent::FileReceived { name, .. } => {
                                    host.status = format!("已收到文件 {name}");
                                }
                            }
                            cx.notify()
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                let result = connection.await.unwrap_or_else(|e| Err(e.into()));
                let retry = if result.is_ok() {
                    Duration::from_millis(350)
                } else {
                    Duration::from_secs(5)
                };
                if this
                    .update(cx, |s, cx| {
                        if let Some(host) = &mut s.sharing {
                            host.pending = None;
                            host.status = match result {
                                Ok(()) => "连接已结束".into(),
                                Err(err) => format!("{}。5 秒后重试", err),
                            };
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
                cx.background_executor().timer(retry).await;
            }
        }));
    }

    fn stop_sharing(&mut self, _: &mut Window, _: &mut Context<Self>) {
        if let Some(share) = &mut self.sharing {
            share.pending = None;
            share.task = None;
            share.status = "共享已停止".into();
            share.options.unattended = false;
        }
    }

    fn decide(&mut self, allow: bool) {
        if let Some(share) = &mut self.sharing
            && let Some(reply) = share.pending.take()
        {
            share.status = if allow {
                "正在建立连接，请留意系统授权窗口"
            } else {
                "已拒绝连接"
            }
            .into();
            let _ = reply.send(allow);
        }
    }

    fn remove_pairing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(share) = &mut self.sharing else {
            return;
        };
        if share.task.is_some() || self.busy {
            return;
        }
        if !share.confirm_remove {
            share.confirm_remove = true;
            return;
        }
        let Some(machine) = share.machine.clone() else {
            return;
        };
        self.busy = true;
        share.status = "正在撤销设备凭据…".into();
        let task = tokio::spawn(async move { machine.unpair(&machine_path()?).await });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update_in(cx, |s, w, cx| {
                s.busy = false;
                if let Some(share) = &mut s.sharing {
                    match result {
                        Ok(()) => {
                            share.machine = None;
                            share.status = "已解除配对".into();
                            share.name.read(cx).focus_handle().focus(w, cx);
                        }
                        Err(e) => share.status = format!("无法解除配对，{e}"),
                    }
                    share.confirm_remove = false;
                    share.options = HostOptions::default();
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Sharing {
    fn video_options(&self, cx: &Context<Desk>) -> Div {
        let mut choices = row();
        for (id, fps, mbps) in [("low", 30, 5), ("balanced", 60, 15), ("fast", 120, 30)] {
            choices = choices.child(
                button(
                    id,
                    format!("{fps} FPS"),
                    self.options.fps == fps,
                    cx,
                    move |s, _, _| {
                        let host = s.sharing.as_mut().unwrap();
                        host.options.fps = fps;
                        host.options.mbps = mbps;
                    },
                )
                .flex_1(),
            );
        }
        col()
            .gap_2()
            .child(
                row()
                    .justify_between()
                    .child(label("画面帧率上限"))
                    .child(label(format!("码率上限 {} Mbit/s", self.options.mbps))),
            )
            .child(choices)
    }

    pub(super) fn render(&self, server: &Entity<Field>, busy: bool, cx: &Context<Desk>) -> Div {
        let active = self.task.is_some();
        let side=col().w(relative(0.4)).h_full().justify_between().bg(rgb(0x16295e))
            .text_color(white()).p_8()
            .child(brand())
            .child(img("desks.svg").w_full().h(px(255.)).object_fit(ObjectFit::Contain))
            .child(col().gap_3()
                .child(heading("共享这台电脑"))
                .child(div().text_color(rgb(0xd6e1ff)).text_sm()
                    .child("仅向信任的组织共享。连接者可以查看桌面、控制鼠标和键盘、读写剪贴板及收发文件。"))
                .child(div().text_color(rgb(0xaebff6)).text_sm()
                    .child("关闭窗口或停止共享即可断开。")));
        let mut form = col().w(px(354.)).gap_4();
        if let Some(machine) = &self.machine {
            let id = machine.enrollment.id;
            let org = machine.enrollment.organization.clone();
            form = form
                .child(heading(if active {
                    "本机正在共享"
                } else {
                    "本机共享"
                }))
                .child(
                    col()
                        .gap_2()
                        .p_4()
                        .rounded_lg()
                        .bg(rgb(WASH))
                        .child(
                            row()
                                .child(div().size_2().rounded_full().bg(rgb(if active {
                                    0x17ad78
                                } else {
                                    0x9babc4
                                })))
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate()
                                        .child(org),
                                ),
                        )
                        .child(label(format!("设备 {id}   ·   {}", machine.server)).truncate()),
                )
                .child(label(if self.status.is_empty() {
                    "共享已关闭".into()
                } else {
                    self.status.clone()
                }))
                .when(active, |form| {
                    form.child(label(format!(
                        "画面上限   {} FPS  ·  {} Mbit/s",
                        self.options.fps, self.options.mbps
                    )))
                });
            if self.confirm_remove {
                form = form
                    .child(label(
                        "这将从组织移除本机，并清除本地凭据。再次共享需要新的配对码。",
                    ))
                    .child(
                        button("remove", "确认解除配对", true, cx, Desk::remove_pairing)
                            .bg(rgb(0xbb3344)),
                    )
                    .child(button("cancel", "取消", false, cx, |s, _, _| {
                        s.sharing.as_mut().unwrap().confirm_remove = false
                    }));
            } else if active {
                if self.pending.is_some() {
                    form = form.child(label("授权仅对本次连接有效。")).child(
                        row()
                            .child(
                                button("decline", "拒绝", false, cx, |s, _, _| s.decide(false))
                                    .flex_1(),
                            )
                            .child(
                                button("approve", "允许本次连接", true, cx, |s, _, _| {
                                    s.decide(true)
                                })
                                .flex_1(),
                            ),
                    );
                } else {
                    form = form.child(label(if self.options.unattended {
                        "已允许组织成员免确认连接"
                    } else {
                        "每次连接都需要本机确认"
                    }));
                }
                form = form.child(
                    button("stop", "停止共享    Esc", true, cx, Desk::stop_sharing)
                        .bg(rgb(0xc7354c)),
                );
            } else {
                form = form
                    .child(self.video_options(cx))
                    .child(
                        button(
                            "unattended",
                            if self.options.unattended {
                                "无人值守    已开启"
                            } else {
                                "无人值守    已关闭"
                            },
                            false,
                            cx,
                            |s, _, _| {
                                let h = s.sharing.as_mut().unwrap();
                                h.options.unattended = !h.options.unattended;
                            },
                        )
                        .justify_between()
                        .child(
                            div()
                                .w(px(34.))
                                .h(px(20.))
                                .rounded_full()
                                .p(px(3.))
                                .flex()
                                .bg(rgb(if self.options.unattended {
                                    BLUE
                                } else {
                                    0x96a5bf
                                }))
                                .when(self.options.unattended, |e| e.justify_end())
                                .child(div().size(px(14.)).bg(white()).rounded_full()),
                        ),
                    )
                    .child(label(if self.options.unattended {
                        "仅本次共享期间免确认，系统可能另行请求授权。"
                    } else {
                        "连接前需要你在本机确认。"
                    }))
                    .child(button("start", "开始共享", true, cx, Desk::start_sharing).h(px(46.)))
                    .child(
                        button("unlink", "解除配对", false, cx, Desk::remove_pairing).bg(white()),
                    );
            }
        } else {
            form = form
                .child(heading("登记本机"))
                .child(label("在主控端选择「添加设备」获取一次性配对码。"))
                .child(server.clone())
                .child(self.name.clone())
                .child(self.code.clone())
                .when(!self.status.is_empty(), |e| {
                    e.child(label(self.status.clone()))
                })
                .child(
                    button(
                        "pair",
                        if busy {
                            "正在登记…"
                        } else {
                            "登记本机"
                        },
                        true,
                        cx,
                        Desk::pair,
                    )
                    .h(px(46.)),
                );
        }
        row().size_full().child(side).child(
            col()
                .relative()
                .flex_1()
                .h_full()
                .justify_center()
                .items_center()
                .child(form)
                .when(!active, |e| {
                    e.child(div().absolute().top_6().right_8().child(button(
                        "back",
                        "返回主控",
                        false,
                        cx,
                        Desk::leave_sharing,
                    )))
                }),
        )
    }
}
