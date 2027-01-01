//! What floats over the remote picture: the button, the performance bar and notices.

use super::{
    Remote,
    core::{FAB_RADIUS, FAB_SIZE, PERF_BAR_HEIGHT, PERF_BAR_TOP, Viewport},
    menu::resolution,
};
use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};
use std::{borrow::Cow, time::Instant};

fn format_mbps(bitrate_kbps: u32) -> String {
    format!("{:.1} Mbps", f64::from(bitrate_kbps) / 1000.0)
}

/// Short delays with a digit more, because there it counts.
fn format_delay(ms: f32) -> Cow<'static, str> {
    let count = if ms < 10. {
        format!("{ms:.1}")
    } else {
        format!("{ms:.0}")
    };
    t!("session.milliseconds", count = count)
}

impl Remote {
    /// One translucent line at the top of the picture. Clicks go through it to the other side.
    pub(super) fn render_perf_bar(&self, viewport: Viewport) -> Div {
        let stats = self.core.stats();
        let report = self.core.picture.report();
        let delay = |ms: Option<f32>| ms.map_or("—".into(), format_delay);
        let encode = report.map_or("—".into(), |host| {
            format!("{} {}", format_delay(host.encode_ms), host.encoder).into()
        });
        let decode = format!("{} {}", format_delay(stats.decode_ms), stats.decoder);
        let size = report.map_or_else(
            || resolution(self.core.dimensions()),
            |host| format!("{} {}", resolution(host.picture), host.codec),
        );
        // The widths keep the bar still while the digits change. Narrow windows leave out what the
        // total contains first.
        let values: [(Cow<str>, f32, Cow<str>, f32); 8] = [
            (t!("session.route"), 0., self.route_name(), 0.),
            (
                t!("session.frame_rate"),
                20.,
                stats.fps.to_string().into(),
                0.,
            ),
            (t!("session.total"), 50., delay(self.core.total_delay()), 0.),
            (t!("session.network"), 50., delay(stats.rtt_ms), 960.),
            (t!("session.encode"), 96., encode, 680.),
            (t!("session.decode"), 96., decode.into(), 680.),
            (
                t!("session.bitrate"),
                59.,
                format_mbps(stats.bitrate_kbps).into(),
                560.,
            ),
            (t!("session.size"), 0., size.into(), 840.),
        ];
        let values = values
            .into_iter()
            .filter(|(.., from)| viewport.width > *from);
        div()
            .absolute()
            .top(px(PERF_BAR_TOP))
            .left_0()
            .w_full()
            .flex()
            .justify_center()
            .child(
                row()
                    .h(px(PERF_BAR_HEIGHT))
                    .px(px(11.))
                    .gap(px(14.))
                    .rounded(px(6.))
                    .bg(rgba(VEIL))
                    .text_size(px(11.))
                    .whitespace_nowrap()
                    .children(values.map(|(label, width, value, _)| {
                        row()
                            .gap(px(5.))
                            .child(div().text_color(rgb(VEIL_INK_SOFT)).child(label))
                            .child(
                                div()
                                    .min_w(px(width))
                                    .text_color(rgb(VEIL_INK))
                                    .child(value),
                            )
                    })),
            )
    }

    pub(super) fn render_fab(
        &self,
        viewport: Viewport,
        direct: bool,
        drawn_above: bool,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let fab = self.core.fab_origin(viewport);
        let opacity = if drawn_above {
            0.
        } else {
            self.core.fab_opacity(viewport)
        };
        div()
            .id("session-fab")
            .role(Role::Button)
            .aria_label(t!("session.menu"))
            .occlude()
            .absolute()
            .left(px(fab.x))
            .top(px(fab.y))
            .size(px(FAB_SIZE))
            .rounded(px(FAB_RADIUS))
            .cursor_pointer()
            .opacity(opacity)
            // The video lies over the window there, and the menu beside the button.
            .when(!direct && !self.core.is_menu_open(), |el| {
                el.shadow(floating_shadow())
            })
            .on_hover(cx.listener(|s, over: &bool, _, cx| {
                if let Some(r) = &mut s.remote
                    && r.core.set_fab_hovered(*over)
                {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, w, cx| {
                    if let Some(r) = &mut s.remote {
                        r.core.begin_fab_press(
                            point(f32::from(e.position.x), f32::from(e.position.y)),
                            Viewport::from_window(w),
                        );
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, e: &MouseUpEvent, w, cx| {
                    if let Some(r) = &mut s.remote
                        && r.core.end_fab_press(
                            point(f32::from(e.position.x), f32::from(e.position.y)),
                            Viewport::from_window(w),
                        )
                    {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .child(logo(FAB_SIZE))
    }

    pub(super) fn render_notice(&self, viewport: Viewport, now: Instant) -> Option<Stateful<Div>> {
        let pal = palette();
        let fab = self.core.fab_origin(viewport);
        let in_the_way = fab.x > viewport.width - 300.0 && fab.y > viewport.height - 120.0;
        let content = if let Some(progress) = self.core.visible_progress(now) {
            let ratio = (progress.transferred as f32 / progress.total.max(1) as f32).clamp(0., 1.);
            col()
                .w(px(220.))
                .gap(px(7.))
                .child(
                    row()
                        .gap(px(10.))
                        .child(icon(
                            if progress.upload {
                                "upload"
                            } else {
                                "download"
                            },
                            14.,
                            pal.ink_soft,
                        ))
                        .child(
                            text(12., pal.ink, progress.name.clone())
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(text(11., pal.ink_soft, format!("{:.0}%", ratio * 100.))),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(2.))
                        .rounded_full()
                        .bg(rgba(pal.fill_strong))
                        .child(
                            div()
                                .w(relative(ratio))
                                .h_full()
                                .rounded_full()
                                .bg(rgb(pal.action)),
                        ),
                )
        } else {
            let (message, is_error) = self.core.active_toast(now)?;
            let color = if is_error { pal.danger_ink } else { pal.ink };
            row()
                .max_w(px(300.))
                .child(text(12., color, message.to_owned()).min_w_0().truncate())
        };
        let notice = floating("transfer-notice")
            .role(Role::Status)
            .absolute()
            .bottom(px(16.))
            .px(px(11.))
            .py(px(8.))
            .child(content);
        Some(if in_the_way {
            notice.left(px(16.))
        } else {
            notice.right(px(16.))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{format_delay, format_mbps};

    #[test]
    fn measurements_read_in_the_units_people_know() {
        assert_eq!(format_mbps(14_800), "14.8 Mbps");
        assert_eq!(format_delay(0.46), "0.5 ms");
        assert_eq!(format_delay(12.4), "12 ms");
    }
}
