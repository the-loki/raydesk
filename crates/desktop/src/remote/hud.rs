//! What floats over the remote picture: the button, the performance bar and notices.

use super::{
    Remote,
    core::{EDGE_MARGIN, FAB_RADIUS, FAB_SIZE, PERF_BAR_HEIGHT, Viewport},
    view::CANVAS,
};
use crate::{desk::Desk, surface::CanvasArea, theme::*, ui::*};
use gpui::{prelude::*, *};
use image::RgbaImage;
use std::{borrow::Cow, sync::Arc, time::Instant};

const PERF_BAR_RADIUS: f32 = 10.;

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

/// How much of the window one pixel of frosted glass covers.
const GRAIN: (f32, f32) = (16., 8.);

/// What frosted glass along the upper edge of the window lets through of a picture that fills
/// `area`: its colors without the details.
fn frosted(
    pixels: &[u8],
    (columns, rows): (u32, u32),
    area: CanvasArea,
    (width, height): (f32, f32),
) -> RgbaImage {
    let behind = |x: f32, y: f32| {
        let x = ((x - area.x) / area.width * columns as f32).floor();
        let y = ((y.clamp(0., height - 1.) - area.y) / area.height * rows as f32).floor();
        let inside = (0. ..columns as f32).contains(&x) && (0. ..rows as f32).contains(&y);
        let start = (y as usize * columns as usize + x as usize) * 4;
        match pixels.get(start..start + 3) {
            Some(color) if inside => [color[0], color[1], color[2]],
            _ => [CANVAS as u8, (CANVAS >> 8) as u8, (CANVAS >> 16) as u8],
        }
    };
    let size = (width / GRAIN.0, height / GRAIN.1);
    RgbaImage::from_fn(size.0.ceil() as u32, size.1.ceil() as u32, |x, y| {
        let mut sum = [0; 3];
        // Three pixels wide and high, which makes the steps between them smooth.
        for i in 0..15 * 7 {
            let (across, down) = ((i % 15) as f32 / 5. - 1., (i / 15) as f32 / 7. * 3. - 1.);
            let color = behind((x as f32 + across) * GRAIN.0, (y as f32 + down) * GRAIN.1);
            for (sum, value) in sum.iter_mut().zip(color) {
                *sum += u32::from(value);
            }
        }
        let [blue, green, red] = sum.map(|sum| (sum / (15 * 7)) as u8);
        image::Rgba([blue, green, red, 0xff])
    })
}

/// A number with its unit, which is smaller.
fn measured(value: Cow<'static, str>) -> Div {
    let number = |number: &str| {
        div()
            .font_weight(FontWeight::MEDIUM)
            .child(number.to_owned())
    };
    match value.split_once(' ') {
        Some((count, unit)) => row().gap(px(3.)).child(number(count)).child(
            div()
                .relative()
                .top(px(1.))
                .text_size(px(10.))
                .text_color(rgb(VEIL_INK_SOFT))
                .child(unit.to_owned()),
        ),
        None => number(&value),
    }
}

impl Remote {
    /// Prepares the glass of the performance bar for the picture as it is now.
    pub(super) fn frost(&mut self, viewport: Viewport, w: &mut Window, cx: &mut Context<Desk>) {
        let strip = (viewport.width, self.core.reserved());
        let pixels = self.shown_pixels().filter(|_| strip.1 > 0.);
        let frost = pixels.map(|pixels| {
            let area = self.core.canvas_area(viewport);
            let frost = frosted(pixels, self.core.dimensions(), area, strip);
            Arc::new(RenderImage::new(vec![image::Frame::new(frost)]))
        });
        if let Some(old) = std::mem::replace(&mut self.frost, frost) {
            cx.drop_image(old, Some(w));
        }
    }

    /// Frosted glass over the picture: first what changes all the time, and behind a line what the
    /// picture is made with. Clicks go through it to the other side.
    pub(super) fn render_perf_bar(&self, viewport: Viewport) -> Div {
        let stats = self.core.stats();
        let report = self.core.picture.report();
        let delay = |ms: Option<f32>| measured(ms.map_or("—".into(), format_delay));
        let name = |name: Option<&str>| {
            div()
                .font_weight(FontWeight::MEDIUM)
                .child(name.unwrap_or("—").to_owned())
        };
        let part = |label: Cow<'static, str>, value: Div| {
            row()
                .gap(px(6.))
                .child(label)
                .child(value.text_color(rgb(VEIL_INK)))
        };
        let encode = report.map(|host| host.encode_ms);
        let rate = format_mbps(stats.bitrate_kbps).into();
        // Every part has the width of a window from which on there is room for it.
        let parts = [
            (
                0.,
                part(t!("session.total"), delay(self.core.total_delay())),
            ),
            (720., part(t!("session.network"), delay(stats.rtt_ms))),
            (720., part(t!("session.encode"), delay(encode))),
            (
                720.,
                part(t!("session.decode"), delay(Some(stats.decode_ms))),
            ),
            (480., part(t!("session.bitrate"), measured(rate))),
            (
                0.,
                part(
                    t!("session.frame_rate"),
                    measured(stats.fps.to_string().into()),
                ),
            ),
            (1100., div().w(px(1.)).h(px(12.)).bg(rgba(0xffffff33))),
            (
                1100.,
                part(
                    t!("session.encoder"),
                    name(report.map(|host| host.encoder.as_str())),
                ),
            ),
            (
                1100.,
                part(t!("session.decoder"), name(Some(stats.decoder))),
            ),
            (
                1100.,
                name(report.map(|host| host.codec.as_str())).text_color(rgb(VEIL_INK)),
            ),
        ];
        let parts = parts
            .into_iter()
            .filter(|(from, _)| viewport.width >= *from);
        let layer = || div().absolute().top_0().left_0().size_full();
        let glass = self.frost.clone().map(|frost| {
            canvas(
                |_, _, _| (),
                move |bar, _, w, _| {
                    let grains = frost.size(0);
                    let glass = size(
                        px(grains.width.0 as f32 * GRAIN.0),
                        px(grains.height.0 as f32 * GRAIN.1),
                    );
                    let glass = Bounds::new(Point::default(), glass);
                    let corners = Corners::all(px(PERF_BAR_RADIUS));
                    let _ = w.paint_image(bar, glass, corners, frost, 0, false);
                },
            )
            .size_full()
        });
        let bar = row()
            .relative()
            .h(px(PERF_BAR_HEIGHT))
            .px(px(16.))
            .gap(px(18.))
            .rounded(px(PERF_BAR_RADIUS))
            .shadow(bar_shadow())
            .text_size(px(12.))
            .text_color(rgb(VEIL_INK_SOFT))
            .whitespace_nowrap()
            .child(layer().children(glass))
            .child(
                layer()
                    .rounded(px(PERF_BAR_RADIUS))
                    .border_1()
                    .border_color(rgba(0xffffff1a))
                    .bg(rgba(VEIL)),
            )
            .children(parts.map(|(_, part)| part));
        row()
            .absolute()
            .top(px(EDGE_MARGIN))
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
    use super::{format_delay, format_mbps, frosted};
    use crate::surface::CanvasArea;

    #[test]
    fn measurements_read_in_the_units_people_know() {
        assert_eq!(format_mbps(14_800), "14.8 Mbps");
        assert_eq!(format_delay(0.46), "0.5 ms");
        assert_eq!(format_delay(12.4), "12 ms");
    }
    #[test]
    fn frosted_glass_shows_the_colors_behind_it_without_the_details() {
        let (white, black, blue) = ([255; 4], [0, 0, 0, 255], [255, 0, 0, 255]);
        // Lines like those of a text on the left half, one color on the right.
        let picture: Vec<u8> = (0..640 * 400)
            .flat_map(|i| match i % 640 {
                x if x >= 320 => blue,
                x if x / 4 % 2 == 0 => white,
                _ => black,
            })
            .collect();
        let area = CanvasArea {
            x: 0.,
            y: 0.,
            width: 1280.,
            height: 800.,
        };
        let glass = frosted(&picture, (640, 400), area, (1280., 46.));
        assert_eq!(glass.dimensions(), (80, 6));
        for x in 4..36 {
            let gray = glass.get_pixel(x, 3).0;
            assert!(gray[..3].iter().all(|v| (100..156).contains(v)), "{gray:?}");
        }
        assert_eq!(glass.get_pixel(60, 3).0, blue);

        // Nothing lies behind it where the picture begins further down.
        let lower = CanvasArea { y: 60., ..area };
        let glass = frosted(&picture, (640, 400), lower, (1280., 46.));
        assert!(
            glass
                .pixels()
                .all(|pixel| pixel.0 == [0x10, 0x0e, 0x0e, 0xff])
        );
    }
}
