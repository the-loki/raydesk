mod device_art;
mod devices;
mod dialog;
mod members;
mod org_menu;
mod palette;
mod rail;

pub(crate) use rail::RailSection;

use crate::{
    desk::Desk,
    hub::{HubTab, Overlay},
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use raydesk_shared::Profile;

impl Desk {
    pub(super) fn devices(&self, p: &Profile, w: &Window, cx: &Context<Self>) -> Div {
        let pal = palette();
        let in_management = self.hub.tab() == HubTab::Organization;
        let rail_section = if in_management {
            RailSection::Organization
        } else {
            RailSection::Devices
        };

        let mut content = col().flex_1().min_w_0().h_full().bg(rgb(pal.bg_app));
        if let Some(org) = p.orgs.get(self.hub.active_org_index()) {
            content = if in_management {
                self.members(content, p, org, pal, cx)
            } else {
                self.machines(content, org, w, pal, cx)
            };
        }
        let status = self.hub.status();
        if !status.is_empty() && !matches!(self.hub.overlay(), Overlay::Dialog(_)) {
            content = content.child(
                div()
                    .px(px(16.))
                    .pb(px(10.))
                    .text_size(px(11.5))
                    .text_color(rgb(pal.status_warn_fg))
                    .child(status.to_owned()),
            );
        }
        row()
            .size_full()
            .gap(px(0.))
            .bg(rgb(pal.bg_app))
            .child(self.render_rail(rail_section, p, pal, cx))
            .child(content)
    }
}
