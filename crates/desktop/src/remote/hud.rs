//! What floats over the remote picture: the button, the performance bar and notices.

use super::{
    Remote,
    core::{FAB_RADIUS, FAB_SIZE, PERF_BAR_HEIGHT, PERF_BAR_TOP, Viewport},
};
use crate::{desk::Desk, theme::*, ui::*};
use gpui::{prelude::*, *};
use std::{
    borrow::Cow,
    time::{Duration, Instant},
};

/// The milliseconds from which on encoding or decoding a picture is felt, and from which on it
/// holds up the next one at 60 per second.
const CODING: [f32; 2] = [10., 17.];

fn format_mbps(bitrate_kbps: u32) -> String {
    format!("{:.1}Mbps", f64::from(bitrate_kbps) / 1000.0)
}

/// Short delays with a digit more, because there it counts.
fn format_delay(ms: f32) -> Cow<'static, str> {
    let count = if ms < 9.95 {
        format!("{ms:.1}")
    } else {
        format!("{ms:.0}")
    };
    t!("session.milliseconds", count = count)
}

/// A name and its value, with room for a long one, so that nothing moves.
fn named(name: Cow<'static, str>, width: f32, value: impl IntoElement) -> Div {
    let value = div()
        .min_w(px(width))
        .font_weight(FontWeight::MEDIUM)
        .child(value);
    row().gap(px(5.)).child(name).child(value)
}

/// The color of a delay, by the milliseconds from which on it is felt and it disturbs.
fn pace(ms: f32, [fair, slow]: [f32; 2]) -> u32 {
    PACES[usize::from(ms >= fair) + usize::from(ms >= slow)]
}

/// A delay with room for 888ms.
fn delay(name: Cow<'static, str>, ms: Option<f32>, usual: [f32; 2]) -> Div {
    let color = ms.map_or(VEIL_INK, |ms| pace(ms, usual));
    let value = div()
        .text_color(rgb(color))
        .child(ms.map_or("—".into(), format_delay));
    named(name, 36., value)
}

impl Remote {
    /// A line of text at the upper edge: what changes all the time, and after a dot what the
    /// picture is made with. Clicks go through it to the other side. Its ground steps back while
    /// the pointer is elsewhere.
    pub(super) fn render_perf_bar(
        &self,
        viewport: Viewport,
        w: &Window,
        cx: &Context<Desk>,
    ) -> Div {
        let stats = self.core.stats();
        let report = self.core.picture.report();
        let known = |name: Option<&String>| name.map_or("—", |name| name).to_owned();
        // Every part has the width of a window from which on there is room for it.
        let parts = [
            (
                0.,
                delay(t!("session.total"), self.core.total_delay(), [50., 100.]),
            ),
            (
                730.,
                delay(
                    t!("session.encode"),
                    report.map(|host| host.encode_ms),
                    CODING,
                ),
            ),
            (730., delay(t!("session.network"), stats.rtt_ms, [40., 80.])),
            (
                730.,
                delay(t!("session.decode"), Some(stats.decode_ms), CODING),
            ),
            (
                0.,
                named(t!("session.frame_rate"), 41., format!("{}FPS", stats.fps)),
            ),
            (
                480.,
                named(t!("session.bitrate"), 58., format_mbps(stats.bitrate_kbps)),
            ),
            (1140., dot(3., VEIL_INK_SOFT)),
            (
                1140.,
                named(
                    t!("session.encoder"),
                    0.,
                    known(report.map(|host| &host.encoder)),
                ),
            ),
            (1140., named(t!("session.decoder"), 0., stats.decoder)),
            (1140., div().child(known(report.map(|host| &host.codec)))),
        ];
        let parts = parts
            .into_iter()
            .filter(|(from, _)| viewport.width >= *from);
        let gray = |part: f32| Hsla::from(rgb(BAR)).opacity(part);
        let ground = div().absolute().inset_0().rounded(px(CORNER));
        // The last known position stays inside after the pointer has left the window.
        let ground = if self.over_bar && w.is_window_hovered() {
            ground.bg(gray(BAR_UNDER_POINTER)).into_any_element()
        } else {
            let fade = Animation::new(Duration::from_millis(600));
            ground
                .with_animation("perf-bar-at-rest", fade, move |el, done| {
                    el.bg(gray(
                        BAR_UNDER_POINTER + (BAR_AT_REST - BAR_UNDER_POINTER) * done,
                    ))
                })
                .into_any_element()
        };
        let bar = row()
            .id("perf-bar")
            .relative()
            .on_hover(cx.listener(|s, over: &bool, _, cx| {
                if let Some(r) = &mut s.remote {
                    r.over_bar = *over;
                    cx.notify();
                }
            }))
            .h(px(PERF_BAR_HEIGHT))
            .px(px(12.))
            .gap(px(22.))
            .text_size(px(11.))
            .text_color(rgb(VEIL_INK))
            .whitespace_nowrap()
            .child(ground)
            .children(parts.map(|(_, part)| part));
        row()
            .absolute()
            .top(px(PERF_BAR_TOP))
            .left_0()
            .w_full()
            .justify_center()
            .child(bar)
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
    use super::{format_delay, format_mbps, pace};
    use crate::theme::PACES;

    #[test]
    fn measurements_read_in_the_units_people_know() {
        assert_eq!(format_mbps(14_800), "14.8Mbps");
        assert_eq!(format_delay(0.46), "0.5ms");
        assert_eq!(format_delay(9.97), "10ms");
        assert_eq!(format_delay(12.4), "12ms");
    }

    #[test]
    fn a_delay_has_the_color_of_how_well_one_can_work_with_it() {
        let usual = [50., 100.];
        let colors = [0., 49.9, 50., 99.9, 100., 900.].map(|ms| pace(ms, usual));
        let [good, fair, slow] = PACES;
        assert_eq!(colors, [good, good, fair, fair, slow, slow]);
    }
}
