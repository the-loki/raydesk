//! The account in the settings: signing in, or who is signed in and the organizations with their
//! members.

use crate::{desk::Desk, hub::Action, preferences::setting, theme::*, top::tab, ui::*};
use gpui::{prelude::*, *};
use raydesk_shared::{Member, Org, Profile};

const FORM_WIDTH: f32 = 264.;

/// Fields below each other in the middle of the window.
pub(crate) fn form() -> Div {
    col().w(px(FORM_WIDTH)).max_w_full().mx_auto().gap(px(11.))
}

/// The button that sends a form.
pub(crate) fn submit(button: Stateful<Div>) -> Stateful<Div> {
    button.h(px(30.)).w_full().mt(px(3.))
}

impl Desk {
    pub(crate) fn account_page(&self, cx: &Context<Self>) -> Stateful<Div> {
        match self.hub.profile() {
            Some(profile) => page("account", self.signed_in(profile, cx)),
            None => page("account", self.sign_in(cx)),
        }
    }

    fn sign_in(&self, cx: &Context<Self>) -> Div {
        let pal = palette();
        let registering = self.hub.is_registering();
        let status = self.hub.status();
        let (title, step, question, other) = if registering {
            (
                t!("auth.create_title"),
                t!("auth.create_account"),
                t!("auth.have_account"),
                t!("auth.sign_in"),
            )
        } else {
            (
                t!("auth.sign_in"),
                t!("auth.sign_in"),
                t!("auth.no_account"),
                t!("auth.register"),
            )
        };
        let label = if self.hub.is_busy() {
            t!("auth.connecting")
        } else {
            step
        };
        form()
            .pt(px(40.))
            .pb(px(16.))
            .child(
                col()
                    .gap(px(2.))
                    .child(text(15., pal.ink, title).line_height(px(22.)))
                    .child(text(11., pal.ink_faint, t!("auth.sign_in_title")).line_height(px(16.))),
            )
            .child(self.user.clone())
            .child(self.password.clone())
            .child(
                row()
                    .justify_between()
                    .child(text(12., pal.ink_soft, t!("auth.keep_password")).line_height(px(18.)))
                    .child(switch(
                        "keep-password",
                        t!("auth.keep_password"),
                        self.settings.keep_password,
                        false,
                        cx,
                        |s, _, cx| s.toggle_keep_password(cx),
                    )),
            )
            .when(!status.is_empty(), |el| {
                let done = status == t!("account.password_changed");
                el.child(
                    alert("auth-alert", status.to_owned())
                        .when(done, |el| el.text_color(rgb(pal.ink))),
                )
            })
            .child(submit(button("auth", label, Look::Next, cx, Self::auth)))
            .child(
                row()
                    .gap(px(6.))
                    .child(text(12., pal.ink_faint, question).line_height(px(18.)))
                    .child(text_link("switch", other, cx, |s, _, _| {
                        s.hub.toggle_registering()
                    })),
            )
    }

    fn signed_in(&self, profile: &Profile, cx: &Context<Self>) -> Div {
        let actions = row()
            .gap(px(16.))
            .child(text_link(
                "change-account-password",
                t!("account.change_password"),
                cx,
                |s, w, cx| s.edit(Action::Password, w, cx),
            ))
            .child(text_link("logout", t!("auth.sign_out"), cx, Self::logout));
        let org = profile.orgs.get(self.hub.active_org_index());
        col()
            .py(px(4.))
            .child(setting(
                profile.name.clone(),
                t!("account.signed_in_note"),
                actions,
            ))
            .children(org.map(|org| self.organization(profile, org, cx)))
            .child(
                row()
                    .pt(px(12.))
                    .gap(px(16.))
                    .child(text_link("create", t!("org.create"), cx, |s, w, cx| {
                        s.edit(Action::Create, w, cx)
                    }))
                    .child(text_link("join", t!("org.join"), cx, |s, w, cx| {
                        s.edit(Action::Join, w, cx)
                    })),
            )
    }

    fn organization(&self, profile: &Profile, org: &Org, cx: &Context<Self>) -> Div {
        let pal = palette();
        let id = org.id;
        let name = if profile.orgs.len() > 1 {
            self.organization_choice(profile, cx)
        } else {
            row()
                .min_w_0()
                .child(text(12., pal.ink_soft, org.name.clone()).truncate())
        };
        let members = if org.role.is_owner() {
            rows(
                org.members
                    .iter()
                    .map(|member| Self::member_row(member, id, member.id == profile.id, cx)),
            )
        } else {
            text(12., pal.ink_faint, t!("org.member_note"))
                .line_height(px(18.))
                .pt(px(10.))
        };
        let edge = rgba(pal.line);
        col()
            .mt(px(8.))
            .child(
                row()
                    .h(px(34.))
                    .gap(px(24.))
                    .justify_between()
                    .border_b_1()
                    .border_color(edge)
                    .child(name)
                    .when(org.role.is_owner(), |el| {
                        el.child(text_link(
                            "invite",
                            t!("members.invite"),
                            cx,
                            move |s, w, cx| s.edit(Action::Invite(id), w, cx),
                        ))
                    }),
            )
            .child(members)
    }

    fn organization_choice(&self, profile: &Profile, cx: &Context<Self>) -> Div {
        let chosen = self.hub.active_org_index();
        row()
            .h_full()
            .min_w_0()
            .gap(px(18.))
            .children(profile.orgs.iter().enumerate().map(|(i, org)| {
                tab(("org", i), org.name.clone(), i == chosen)
                    .text_size(px(12.))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.hub.select_org(i);
                        cx.notify();
                    }))
            }))
    }

    fn member_row(member: &Member, org: i64, is_self: bool, cx: &Context<Self>) -> Div {
        let pal = palette();
        let id = member.id;
        let name = member.name.clone();
        let role = if member.role.is_owner() {
            t!("members.owner")
        } else {
            t!("members.member")
        };
        row()
            .h(px(38.))
            .gap(px(6.))
            .child(text(12., pal.ink, name.clone()).min_w_0().truncate())
            .when(is_self, |el| {
                el.child(text(11., pal.ink_faint, t!("members.you")).flex_none())
            })
            .child(div().flex_1())
            .child(text(11., pal.ink_faint, role).flex_none())
            .when(!member.role.is_owner(), |el| {
                el.child(
                    text_link(
                        ("remove", id as usize),
                        t!("members.remove"),
                        cx,
                        move |s, w, cx| {
                            let name = name.clone();
                            s.edit(Action::Remove { org, id, name }, w, cx)
                        },
                    )
                    .ml(px(12.)),
                )
            })
    }
}
