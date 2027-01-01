//! The bar at the top of the main window. On the first page it takes the number or the name of
//! another computer, like the address bar of a browser. In the settings it holds their tabs.

use crate::{
    desk::{Desk, Page},
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use std::borrow::Cow;

fn bar() -> Div {
    row()
        .w_full()
        .h(px(TOP_HEIGHT))
        .flex_none()
        .pl(px(PAGE_MARGIN))
        .pr(px(14.))
}

impl Desk {
    pub(crate) fn address_bar(&self, w: &Window, cx: &Context<Self>) -> Div {
        let pal = palette();
        let dial = self.dial.read(cx);
        let dialing = !dial.value.trim().is_empty();
        let edge = if dial.active(w) {
            pal.line_focus
        } else {
            pal.line
        };
        bar()
            .gap(px(14.))
            .child(logo(20.))
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .h(px(30.))
                    .pl(px(10.))
                    .pr(px(3.))
                    .gap(px(8.))
                    .rounded(px(7.))
                    .bg(rgb(pal.well))
                    .shadow(sunken())
                    .border_1()
                    .border_color(rgba(edge))
                    .child(icon("search", 13., pal.ink_faint))
                    .child(div().flex_1().min_w_0().child(self.dial.clone()))
                    .when(dialing, |el| {
                        el.child(
                            button("dial", t!("devices.connect"), Look::Next, cx, Self::dial)
                                .h(px(22.))
                                .px(px(10.))
                                .rounded(px(5.)),
                        )
                    }),
            )
            .child(
                row()
                    .flex_none()
                    .gap(px(6.))
                    .child(match self.hub.profile() {
                        Some(profile) => Self::account_button(profile.name.clone(), cx),
                        None => text_link("sign-in", t!("auth.sign_in"), cx, |s, w, cx| {
                            s.show_page(Page::Account, w, cx)
                        })
                        .px(px(6.)),
                    })
                    .child(Self::bar_button(
                        "settings",
                        t!("nav.settings"),
                        "settings",
                        Page::Sharing,
                        cx,
                    )),
            )
    }

    /// The first letter of the account.
    fn account_button(name: String, cx: &Context<Self>) -> Stateful<Div> {
        let initial: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
        row()
            .id("account")
            .role(Role::Button)
            .aria_label(name)
            .size(px(24.))
            .mx(px(1.))
            .flex_none()
            .justify_center()
            .pb(px(1.))
            .rounded_full()
            .bg(shaded(palette().button_hover, 0.8))
            .shadow(raised(0xffffff24))
            .text_size(px(11.))
            .text_color(rgb(palette().ink))
            .cursor_pointer()
            .hover(|s| s.opacity(0.85))
            .child(initial)
            .on_click(cx.listener(|s, _, w, cx| {
                s.show_page(Page::Account, w, cx);
                cx.notify();
            }))
    }

    fn bar_button(
        id: &'static str,
        label: Cow<'static, str>,
        glyph: &'static str,
        page: Page,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        row()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .size(px(26.))
            .flex_none()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(palette().fill)))
            .active(|s| s.bg(rgba(palette().fill_pressed)))
            .child(icon(glyph, 16., palette().ink_soft))
            .on_click(cx.listener(move |s, _, w, cx| {
                s.show_page(page, w, cx);
                cx.notify();
            }))
    }

    /// The way back and the tabs of the settings, or the title of the page about the server.
    pub(crate) fn settings_bar(&self, cx: &Context<Self>) -> Div {
        let server = self.page == Page::Server;
        let back = if server { Page::Program } else { Page::Home };
        let bar = bar()
            .gap(px(12.))
            .border_b_1()
            .border_color(rgba(palette().line))
            .child(Self::bar_button("back", t!("nav.back"), "back", back, cx).ml(px(-6.)));
        if server {
            return bar.child(text(13., palette().ink, t!("settings.server")).pb(px(1.)));
        }
        let tabs = [
            ("sharing-tab", t!("settings.sharing"), Page::Sharing),
            ("account-tab", t!("settings.account"), Page::Account),
            ("program-tab", t!("settings.program"), Page::Program),
        ];
        bar.child(
            row()
                .h_full()
                .gap(px(20.))
                .children(tabs.map(|(id, label, page)| {
                    tab(id, label, self.page == page).on_click(cx.listener(move |s, _, w, cx| {
                        s.show_page(page, w, cx);
                        cx.notify();
                    }))
                })),
        )
    }
}

/// One of several names, which is underlined while it is the chosen one.
pub(crate) fn tab(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    open: bool,
) -> Stateful<Div> {
    let pal = palette();
    let label = label.into();
    row()
        .id(id)
        .role(Role::Tab)
        .aria_label(label.clone())
        .aria_selected(open)
        .relative()
        .h_full()
        .max_w(px(200.))
        .text_size(px(13.))
        .text_color(rgb(if open { pal.ink } else { pal.ink_faint }))
        .cursor_pointer()
        .hover(|s| s.text_color(rgb(palette().ink)))
        .child(div().pb(px(2.)).truncate().child(label))
        .when(open, |el| {
            el.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(-1.))
                    .h(px(1.))
                    .bg(rgb(pal.ink)),
            )
        })
}
