//! Everything that is set once. Each change holds at once.

use crate::{
    desk::{Desk, Page},
    hub::Action,
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use raydesk_client::{autostart, settings::languages};
use std::borrow::Cow;

/// Frames per second and the megabits per second that go with them.
const VIDEO: [(u32, u32); 3] = [(30, 5), (60, 15), (120, 30)];

/// One setting: what it is, a few words when it needs them, and its control.
fn setting(
    name: Cow<'static, str>,
    note: impl Into<SharedString>,
    control: impl IntoElement,
) -> Div {
    let pal = palette();
    let note = note.into();
    row()
        .min_h(px(48.))
        .py(px(7.))
        .gap(px(24.))
        .justify_between()
        .child(
            col()
                .min_w_0()
                .child(text(13., pal.ink, name).line_height(px(18.)))
                .when(!note.is_empty(), |el| {
                    el.child(text(12., pal.ink_faint, note).line_height(px(16.)))
                }),
        )
        .child(row().flex_none().gap(px(12.)).child(control))
}

fn group_title(title: Cow<'static, str>) -> Div {
    text(12., palette().ink_soft, title)
        .line_height(px(16.))
        .mb(px(6.))
}

/// A button that is there only while nobody controls this computer.
fn lockable(button: Stateful<Div>, locked: bool) -> Div {
    div().when(!locked, |el| el.child(button))
}

impl Desk {
    pub(crate) fn settings_page(&self, cx: &Context<Self>) -> Stateful<Div> {
        let content = col()
            .child(group_title(t!("settings.sharing")))
            .child(rows(self.sharing_settings(cx)))
            .child(group_title(t!("settings.program")).mt(px(18.)))
            .child(rows(self.program_settings(cx)));
        page(
            "settings",
            page_title(t!("nav.settings")),
            self.hub.status(),
            content,
        )
    }

    fn sharing_settings(&self, cx: &Context<Self>) -> Vec<Div> {
        let view = self.sharing.view();
        let locked = view.controller.is_some();
        let permanent = row()
            .gap(px(12.))
            .when(view.has_password && !locked, |el| {
                el.child(small(button(
                    "change-password",
                    t!("settings.change"),
                    Look::Plain,
                    cx,
                    |s, w, cx| s.edit(Action::AccessPassword, w, cx),
                )))
            })
            .child(switch(
                "password",
                t!("access.password"),
                view.password_on,
                locked,
                cx,
                Self::toggle_password,
            ));
        let random = segments(
            "renewal",
            [
                (t!("settings.daily").into(), false),
                (t!("settings.each_use").into(), true),
            ],
            view.single_use,
            locked,
            cx,
            |s, single_use, _| s.choose_single_use(single_use),
        );
        let video = segments(
            "video",
            VIDEO.map(|(fps, mbps)| (t!("settings.frames", count = fps).into(), (fps, mbps))),
            (view.fps, view.mbps),
            locked,
            cx,
            |s, (fps, mbps), cx| s.choose_video(fps, mbps, cx),
        );
        let inbox = view.inbox.clone();
        let mut rows = vec![
            setting(
                t!("access.password"),
                t!("settings.password_note"),
                permanent,
            ),
            setting(t!("access.random"), t!("settings.random_note"), random),
            setting(
                t!("settings.smoothness"),
                t!("settings.smoothness_note"),
                video,
            ),
            setting(
                t!("settings.received"),
                view.inbox.display().to_string(),
                small(button(
                    "open-inbox",
                    t!("session.open_folder"),
                    Look::Plain,
                    cx,
                    move |_, _, cx| cx.reveal_path(&inbox),
                )),
            ),
        ];
        if !view.organization.is_empty() {
            let note = match view.account.as_str() {
                "" => t!("settings.owned_unknown"),
                account => t!("settings.owned", account = account),
            };
            rows.push(setting(
                t!("settings.belongs", organization = view.organization),
                note,
                lockable(
                    small(button(
                        "leave",
                        t!("sharing.unpair"),
                        Look::Plain,
                        cx,
                        |s, w, cx| s.edit(Action::Leave, w, cx),
                    )),
                    locked,
                ),
            ));
        } else if self.can_adopt() {
            rows.push(setting(
                t!("settings.free"),
                t!("settings.free_note"),
                lockable(
                    small(button(
                        "adopt",
                        t!("settings.adopt"),
                        Look::Plain,
                        cx,
                        |s, w, cx| s.edit(Action::Adopt, w, cx),
                    )),
                    locked,
                ),
            ));
        }
        rows
    }

    fn program_settings(&self, cx: &Context<Self>) -> Vec<Div> {
        let locked = self.sharing.view().controller.is_some();
        let starts = autostart::is_on();
        vec![
            setting(
                t!("settings.autostart"),
                t!("settings.autostart_note"),
                switch(
                    "autostart",
                    t!("settings.autostart"),
                    starts,
                    false,
                    cx,
                    move |s, _, _| {
                        if let Err(e) = autostart::set(!starts) {
                            s.hub.set_status(format!("{e:#}"));
                        }
                    },
                ),
            ),
            setting(t!("settings.language"), "", Self::language_choice(cx)),
            setting(
                t!("settings.server"),
                self.settings.server.clone(),
                lockable(
                    small(button(
                        "server",
                        t!("settings.change"),
                        Look::Plain,
                        cx,
                        |s, w, cx| s.show_page(Page::Server, w, cx),
                    )),
                    locked,
                ),
            ),
        ]
    }

    pub(crate) fn language_choice(cx: &Context<Self>) -> Div {
        let all = languages();
        let shown = all.iter().position(|(_, shown)| *shown);
        let names = all
            .iter()
            .enumerate()
            .map(|(i, (locale, _))| (t!("language.name", locale = locale).into(), Some(i)));
        segments("language", names, shown, false, cx, |s, chosen, cx| {
            if let Some((locale, _)) = chosen.and_then(|i| languages().into_iter().nth(i)) {
                s.switch_language(&locale, cx)
            }
        })
    }
}
