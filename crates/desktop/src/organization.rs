//! The people who share computers in an organization.

use crate::{desk::Desk, hub::Action, theme::*, ui::*};
use gpui::{prelude::*, *};
use raydesk_shared::{Member, Org, Profile};

impl Desk {
    pub(crate) fn organization_page(&self, profile: &Profile, cx: &Context<Self>) -> Stateful<Div> {
        let org = profile.orgs.get(self.hub.active_org_index());
        let several = profile.orgs.len() > 1;
        let title = match org {
            Some(org) if !several => org.name.clone(),
            _ => t!("nav.organization").into(),
        };
        let heading = row()
            .justify_between()
            .gap(px(24.))
            .child(page_title(title))
            .children(org.filter(|org| org.role.is_owner()).map(|org| {
                let id = org.id;
                button(
                    "invite",
                    t!("members.invite"),
                    Look::Next,
                    cx,
                    move |s, w, cx| s.edit(Action::Invite(id), w, cx),
                )
            }));
        let content = col()
            .when(several, |el| {
                el.child(self.organization_choice(profile, cx))
            })
            .children(org.map(|org| Self::member_list(profile, org, cx)))
            .child(
                row()
                    .pt(px(14.))
                    .gap(px(18.))
                    .child(text_link("create", t!("org.create"), cx, |s, w, cx| {
                        s.edit(Action::Create, w, cx)
                    }))
                    .child(text_link("join", t!("org.join"), cx, |s, w, cx| {
                        s.edit(Action::Join, w, cx)
                    })),
            );
        page("organization", heading, self.hub.status(), content)
    }

    fn organization_choice(&self, profile: &Profile, cx: &Context<Self>) -> Div {
        let pal = palette();
        let chosen = self.hub.active_org_index();
        row()
            .flex_wrap()
            .gap(px(20.))
            .pb(px(10.))
            .children(profile.orgs.iter().enumerate().map(|(i, org)| {
                let open = i == chosen;
                div()
                    .id(("org", i))
                    .role(Role::Tab)
                    .aria_label(org.name.clone())
                    .aria_selected(open)
                    .max_w(px(220.))
                    .truncate()
                    .pb(px(5.))
                    .border_b_2()
                    .border_color(if open { rgb(pal.ink) } else { rgba(0x00000000) })
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .text_color(rgb(if open { pal.ink } else { pal.ink_faint }))
                    .cursor_pointer()
                    .hover(|s| s.text_color(rgb(palette().ink)))
                    .child(org.name.clone())
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.hub.select_org(i);
                        cx.notify();
                    }))
            }))
    }

    fn member_list(profile: &Profile, org: &Org, cx: &Context<Self>) -> Div {
        let pal = palette();
        if !org.role.is_owner() {
            return text(13., pal.ink_soft, t!("org.member_note")).line_height(px(20.));
        }
        rows(
            org.members
                .iter()
                .map(|member| Self::member_row(member, org.id, member.id == profile.id, cx)),
        )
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
            .h(px(42.))
            .gap(px(8.))
            .child(text(13., pal.ink, name.clone()).min_w_0().truncate())
            .when(is_self, |el| {
                el.child(text(12., pal.ink_faint, t!("members.you")).flex_none())
            })
            .child(div().flex_1())
            .child(text(12., pal.ink_faint, role).flex_none())
            .when(!member.role.is_owner(), |el| {
                el.child(
                    small(button(
                        ("remove", id as usize),
                        t!("members.remove"),
                        Look::Plain,
                        cx,
                        move |s, w, cx| {
                            let name = name.clone();
                            s.edit(Action::Remove { org, id, name }, w, cx)
                        },
                    ))
                    .ml(px(4.)),
                )
            })
    }
}
