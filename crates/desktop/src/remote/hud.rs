use super::{
    Remote,
    core::{FAB_RADIUS, FAB_SIZE, Viewport},
};
use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};
use std::{borrow::Cow, time::Instant};

fn format_mbps(bitrate_kbps: u32) -> String {
    format!("{:.1} Mbps", f64::from(bitrate_kbps) / 1000.0)
}

fn decode_health_color(decode_ms: f32) -> u32 {
    if decode_ms <= 8.0 {
        PALETTE.status_online_fg
    } else if decode_ms <= 16.0 {
        PALETTE.status_warn_fg
    } else {
        PALETTE.danger_ghost_fg
    }
}

fn rtt_health_color(rtt_ms: Option<f32>) -> u32 {
    match rtt_ms {
        None => PALETTE.text_muted,
        Some(ms) if ms < 25.0 => PALETTE.status_online_fg,
        Some(ms) if ms <= 60.0 => PALETTE.status_warn_fg,
        Some(_) => PALETTE.danger_ghost_fg,
    }
}

impl Remote {
    pub(super) fn render_perf_bar(&self, pal: &Palette) -> Stateful<Div> {
        let route_label = if self.core.is_relayed() {
            t!("session.route_relay")
        } else {
            t!("session.route_direct")
        };
        let route_col = if self.core.is_relayed() {
            pal.status_warn_fg
        } else {
            pal.status_online_fg
        };
        let stats = self.core.stats();
        let codec_label = if stats.decoder.is_empty() {
            "H.264".to_owned()
        } else {
            format!("H.264 · {}", stats.decoder)
        };
        let decode_text = format!("{:.1}ms", stats.decode_ms);
        let decode_col = decode_health_color(stats.decode_ms);
        let rtt_text = match stats.rtt_ms {
            Some(ms) if ms >= 10.0 => format!("{:.0}ms", ms),
            Some(ms) => format!("{:.1}ms", ms),
            None => "—".into(),
        };
        let rtt_col = rtt_health_color(stats.rtt_ms);
        let (w, h) = self.core.dimensions();
        let res_text = if w > 0 && h > 0 {
            format!("{w}×{h}")
        } else {
            "—".into()
        };

        let sep = || div().w(px(1.)).h(px(11.)).bg(rgba(0xffffff24));
        let seg = |label: Cow<'static, str>, value: String, color: u32| {
            row()
                .gap(px(4.))
                .when(!label.is_empty(), |el| {
                    el.child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(11.))
                            .text_color(rgb(pal.text_muted))
                            .child(label),
                    )
                })
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(color))
                        .child(value),
                )
        };

        div()
            .id("session-perf-wrap")
            .absolute()
            .top(px(10.))
            .left_0()
            .w_full()
            .flex()
            .justify_center()
            .child(
                row()
                    .id("session-perf-bar")
                    .h(px(26.))
                    .px(px(12.))
                    .gap(px(8.))
                    .rounded_full()
                    .bg(rgba(pal.bg_hud_glass))
                    .border_1()
                    .border_color(rgba(pal.border_strong))
                    .shadow(hud_shadow())
                    .child(
                        row().gap(px(5.)).child(dot(5.5, route_col)).child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(route_col))
                                .child(route_label),
                        ),
                    )
                    .child(sep())
                    .child(seg("".into(), codec_label, pal.text_primary))
                    .child(sep())
                    .child(seg(t!("session.decode"), decode_text, decode_col))
                    .child(sep())
                    .child(seg(t!("session.network"), rtt_text, rtt_col))
                    .child(sep())
                    .child(seg("".into(), res_text, pal.text_primary))
                    .child(sep())
                    .child(seg(
                        "".into(),
                        format!("{} FPS", stats.fps),
                        pal.text_primary,
                    ))
                    .child(sep())
                    .child(seg(
                        "".into(),
                        format_mbps(stats.bitrate_kbps),
                        pal.text_primary,
                    )),
            )
    }

    pub(super) fn render_fab(
        &self,
        viewport: Viewport,
        now: Instant,
        direct: bool,
        pal: &Palette,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let fab = self.core.fab_origin(viewport);
        let open = self.core.is_menu_open();
        let hovered = self.core.is_fab_hovered();
        let dragging = self.core.is_dragging_fab();
        let quiet = viewport.fullscreen && !open && !hovered && !dragging;
        let status_rgb = self.core.fab_status_rgb(now);
        let active_ring = open || hovered || dragging;

        let mut btn = div()
            .id("session-fab")
            .role(Role::Button)
            .aria_label(t!("session.menu"))
            .occlude()
            .absolute()
            .left(px(fab.x))
            .top(px(fab.y))
            .size(px(FAB_SIZE))
            .rounded(px(FAB_RADIUS))
            .border_1()
            .border_color(if active_ring {
                rgb(pal.ring_focus)
            } else {
                rgba(0xffffff38)
            })
            .when(quiet, |el| el.opacity(0.42))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer();

        // When X11 direct surface punches a rounded cutout for the FAB, paint opaque
        // Twilight Slate inside the hole so there is zero translucent border fringe.
        btn = if direct {
            btn.bg(rgb(pal.bg_hud_solid))
        } else {
            btn.bg(rgba(if active_ring {
                pal.bg_hud_glass
            } else {
                pal.bg_fab_glass
            }))
            .shadow(fab_shadow())
        };

        btn.on_hover(cx.listener(|s, over: &bool, _, cx| {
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
        .child(
            img("logo.png")
                .size(px(30.))
                .rounded(px(7.))
                .object_fit(ObjectFit::Contain),
        )
        .child(
            div()
                .absolute()
                .right(px(3.))
                .bottom(px(3.))
                .size(px(6.5))
                .rounded_full()
                .bg(rgb(status_rgb))
                .border_1()
                .border_color(rgb(pal.bg_hud_solid)),
        )
    }

    pub(super) fn render_transfer_toast(
        &self,
        viewport: Viewport,
        now: Instant,
        pal: &Palette,
    ) -> Option<Stateful<Div>> {
        let fab = self.core.fab_origin(viewport);
        let anchor_left = fab.x > viewport.width - 280.0 && fab.y > viewport.height - 120.0;

        if let Some(prog) = self.core.visible_progress(now) {
            let ratio = (prog.transferred as f32 / prog.total.max(1) as f32).clamp(0.0, 1.0);
            let pct = (ratio * 100.0).round() as u32;
            let mut card = col()
                .id("transfer-toast")
                .occlude()
                .absolute()
                .bottom(px(14.))
                .w(px(248.))
                .p(px(10.))
                .gap(px(6.))
                .rounded(px(10.))
                .bg(rgba(pal.bg_hud_glass))
                .border_1()
                .border_color(rgba(pal.border_strong))
                .shadow(hud_shadow());
            card = if anchor_left {
                card.left(px(14.))
            } else {
                card.right(px(14.))
            };
            return Some(
                card.child(
                    row()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            row()
                                .min_w_0()
                                .flex_1()
                                .gap(px(5.))
                                .child(icon(
                                    if prog.upload {
                                        "icon/upload.svg"
                                    } else {
                                        "icon/download.svg"
                                    },
                                    11.5,
                                    pal.accent_text,
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(pal.text_primary))
                                        .truncate()
                                        .child(prog.name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.))
                                .text_color(rgb(pal.text_secondary))
                                .child(format!("{pct}%")),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(3.))
                        .rounded_full()
                        .bg(rgb(pal.bg_surface_2))
                        .overflow_hidden()
                        .child(div().w(relative(ratio)).h_full().bg(brand_gradient())),
                ),
            );
        }
        let (text, is_error) = self.core.active_toast(now)?;
        let mut toast = row()
            .id("transfer-toast")
            .occlude()
            .absolute()
            .bottom(px(14.))
            .max_w(px(264.))
            .h(px(34.))
            .px(px(12.))
            .gap(px(7.))
            .rounded(px(9.))
            .bg(rgba(pal.bg_hud_glass))
            .border_1()
            .border_color(if is_error {
                rgb(pal.danger_ghost_border)
            } else {
                rgba(pal.border_strong)
            })
            .shadow(hud_shadow())
            .child(dot(
                6.,
                if is_error {
                    pal.danger_solid
                } else {
                    pal.status_online_fg
                },
            ))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(pal.text_primary))
                    .truncate()
                    .child(text.to_owned()),
            );
        toast = if anchor_left {
            toast.left(px(14.))
        } else {
            toast.right(px(14.))
        };
        Some(toast)
    }
}

#[cfg(test)]
mod tests {
    use super::{decode_health_color, format_mbps, rtt_health_color};
    use crate::theme::PALETTE;

    #[test]
    fn telemetry_colors_follow_health_thresholds_and_bitrate_reads_in_megabits() {
        assert_eq!(format_mbps(14_800), "14.8 Mbps");
        assert_eq!(decode_health_color(2.5), PALETTE.status_online_fg);
        assert_eq!(decode_health_color(12.0), PALETTE.status_warn_fg);
        assert_eq!(decode_health_color(22.0), PALETTE.danger_ghost_fg);
        assert_eq!(rtt_health_color(None), PALETTE.text_muted);
        assert_eq!(rtt_health_color(Some(8.0)), PALETTE.status_online_fg);
        assert_eq!(rtt_health_color(Some(42.0)), PALETTE.status_warn_fg);
        assert_eq!(rtt_health_color(Some(90.0)), PALETTE.danger_ghost_fg);
    }
}
