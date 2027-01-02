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

const PERF_BAR_RADIUS: f32 = 6.;
const CURVE: (f32, f32) = (40., 16.);

fn format_mbps(bitrate_kbps: u32) -> String {
    format!("{:.1} Mbps", f64::from(bitrate_kbps) / 1000.0)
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

/// How much of the window one pixel of frosted glass covers.
const GRAIN: (f32, f32) = (16., 8.);

/// What frosted glass along the upper edge of the window lets through of a picture that fills
/// `area`: its colors, lightened and without the details.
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
        let [blue, green, red] = sum.map(|sum| sum as f32 / (15. * 7.));
        let gray = 0.07 * blue + 0.72 * green + 0.21 * red;
        // White glass washes the colors out, so they are made stronger.
        let strong = |color: f32| {
            let color = gray + (color - gray) * 2.2;
            (color * GLASS_LIGHT.0 + GLASS_LIGHT.1).round() as u8
        };
        image::Rgba([strong(blue), strong(green), strong(red), 0xff])
    })
}

/// Where the last values lie in a curve, the newest at the right and the greatest at the top.
fn curve(values: &[f32]) -> Vec<Point<Pixels>> {
    let (right, bottom) = (CURVE.0 - 3., CURVE.1 - 1.5);
    let top = values.iter().copied().fold(1., f32::max);
    let newest = values.len().saturating_sub(1);
    let step = (right - 1.) / newest.max(1) as f32;
    let place = |(n, value): (usize, &f32)| {
        let x = right - (newest - n) as f32 * step;
        point(px(x), px(bottom - value / top * (bottom - 3.5)))
    };
    values.iter().enumerate().map(place).collect()
}

fn draw_curve(values: Vec<f32>) -> impl IntoElement {
    let draw = move |bounds: Bounds<Pixels>, _: (), w: &mut Window, _: &mut App| {
        let points: Vec<_> = curve(&values).iter().map(|p| bounds.origin + *p).collect();
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            return;
        };
        let mut line = PathBuilder::stroke(px(1.25));
        line.add_polygon(&points, false);
        let mut area = points.clone();
        area.extend([
            point(last.x, bounds.bottom()),
            point(first.x, bounds.bottom()),
        ]);
        let mut under = PathBuilder::fill();
        under.add_polygon(&area, true);
        let shade = |part| rgba(palette().ink << 8 | part);
        let fade = linear_gradient(
            180.,
            linear_color_stop(shade(0x40), 0.),
            linear_color_stop(shade(0), 1.),
        );
        if points.len() > 1
            && let (Ok(under), Ok(line)) = (under.build(), line.build())
        {
            w.paint_path(under, fade);
            w.paint_path(line, rgb(GLASS_INK_SOFT));
        }
        let dot = Bounds::centered_at(*last, size(px(3.5), px(3.5)));
        w.paint_quad(fill(dot, rgb(palette().ink)).corner_radii(px(1.75)));
    };
    canvas(|_, _, _| (), draw)
        .flex_none()
        .w(px(CURVE.0))
        .h(px(CURVE.1))
}

fn medium(content: impl Into<SharedString>) -> Div {
    div()
        .text_color(rgb(palette().ink))
        .font_weight(FontWeight::MEDIUM)
        .child(content.into())
}

/// A number with its unit, which is smaller. The width has room for a long one, so that the bar
/// keeps still.
fn measured(value: &str, width: f32) -> Div {
    let (number, unit) = value.split_once(' ').unwrap_or((value, ""));
    let unit = div()
        .relative()
        .top(px(0.5))
        .text_size(px(10.))
        .child(unit.to_owned());
    row()
        .min_w(px(width))
        .gap(px(2.))
        .child(medium(number.to_owned()))
        .child(unit)
}

/// A delay with room for 888 ms.
fn delay(ms: Option<f32>) -> Div {
    measured(&ms.map_or("—".into(), format_delay), 36.)
}

fn named(name: Cow<'static, str>, value: Div) -> Div {
    row().gap(px(4.)).child(name).child(value)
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

    /// The delay as a line of its parts, and the number of each.
    fn render_delay_parts(&self) -> [Div; 4] {
        let shares = self.core.delay_shares();
        let rest = palette().ink << 8 | 0x33;
        let [network, encode, decode] = DELAY_PARTS.map(|color| color << 8 | 0xff);
        let track = shares.into_iter().zip([network, encode, decode, rest]);
        let track = track.map(|(share, color)| {
            div()
                .h_full()
                .min_w(px(2.))
                .flex_basis(px(0.))
                .flex_grow(share)
                .rounded(px(1.))
                .bg(rgba(color))
        });
        let part = |n: usize, name, ms| {
            row()
                .gap(px(4.))
                .child(dot(5., DELAY_PARTS[n]))
                .child(named(name, delay(ms)))
        };
        let encoding = self.core.picture.report().map(|host| host.encode_ms);
        let stats = self.core.stats();
        [
            row().w(px(56.)).h(px(4.)).gap(px(1.5)).children(track),
            part(0, t!("session.network"), stats.rtt_ms),
            part(1, t!("session.encode"), encoding),
            part(2, t!("session.decode"), Some(stats.decode_ms)),
        ]
    }

    /// One line of frosted glass over the picture: the pictures in a second, the delay with its
    /// parts, the data, and what the picture is made with. Clicks go through it to the other side.
    pub(super) fn render_perf_bar(&self, viewport: Viewport) -> Div {
        let stats = self.core.stats();
        let report = self.core.picture.report();
        let (fps, rates) = self.core.recent();
        let known = |name: Option<&String>| medium(name.map_or("—", |name| name).to_owned());
        // Every part has the width of a window from which on there is room for it.
        let from = |width: f32| viewport.width >= width;
        let group = || row().h_full().gap(px(8.)).px(px(10.));
        let line = || {
            div()
                .w(px(1.))
                .h(px(12.))
                .bg(rgba(palette().ink << 8 | 0x2e))
        };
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
        let layer = || div().absolute().top_0().left_0().size_full();
        let bar = row()
            .relative()
            .h(px(PERF_BAR_HEIGHT))
            .px(px(3.))
            .rounded(px(PERF_BAR_RADIUS))
            .shadow(bar_shadow())
            .text_size(px(11.))
            .line_height(px(14.))
            .text_color(rgb(GLASS_INK_SOFT))
            .whitespace_nowrap()
            .child(layer().children(glass))
            .child(
                layer()
                    .rounded(px(PERF_BAR_RADIUS))
                    .border_1()
                    .border_color(rgba(0xffffff66))
                    .bg(rgba(GLASS)),
            )
            .child(
                group()
                    .child(measured(&format!("{} FPS", stats.fps), 40.))
                    .when(from(780.), |el| el.child(draw_curve(fps))),
            )
            .child(line())
            .child(
                group()
                    .child(named(t!("session.total"), delay(self.core.total_delay())))
                    .when(from(690.), |el| el.children(self.render_delay_parts())),
            )
            .when(from(480.), |el| {
                let rate = measured(&format_mbps(stats.bitrate_kbps), 57.);
                el.child(line()).child(
                    group()
                        .child(rate)
                        .when(from(780.), |el| el.child(draw_curve(rates))),
                )
            })
            .when(from(1100.), |el| {
                let encoder = known(report.map(|host| &host.encoder));
                let codec = known(report.map(|host| &host.codec));
                el.child(line()).child(
                    group()
                        .child(named(t!("session.encoder"), encoder))
                        .child(named(t!("session.decoder"), medium(stats.decoder)))
                        .child(
                            codec
                                .px(px(5.))
                                .rounded(px(3.))
                                .text_size(px(10.))
                                .bg(rgba(palette().ink << 8 | 0x1a)),
                        ),
                )
            });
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
    use super::{curve, format_delay, format_mbps, frosted};
    use crate::surface::CanvasArea;

    #[test]
    fn measurements_read_in_the_units_people_know() {
        assert_eq!(format_mbps(14_800), "14.8 Mbps");
        assert_eq!(format_delay(0.46), "0.5 ms");
        assert_eq!(format_delay(9.97), "10 ms");
        assert_eq!(format_delay(12.4), "12 ms");
    }
    #[test]
    fn a_curve_fills_its_width_with_the_newest_at_the_right_and_the_greatest_at_the_top() {
        let places = |values: &[f32]| -> Vec<(f32, f32)> {
            let points = curve(values);
            points.iter().map(|p| (p.x.into(), p.y.into())).collect()
        };
        assert_eq!(places(&[]), []);
        assert_eq!(places(&[0.]), [(37., 14.5)]);
        let points = places(&[30., 60., 0.]);
        assert_eq!(points, [(1., 9.), (19., 3.5), (37., 14.5)]);
    }

    #[test]
    fn frosted_glass_shows_light_colors_of_what_is_behind_it_without_the_details() {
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
        let glass = frosted(&picture, (640, 400), area, (1280., 42.));
        assert_eq!(glass.dimensions(), (80, 6));
        for x in 4..36 {
            let gray = glass.get_pixel(x, 3).0;
            assert!(gray[..3].iter().all(|v| (150..200).contains(v)), "{gray:?}");
        }
        let [blue, green, red, _] = glass.get_pixel(60, 3).0;
        assert!(blue == 255 && green < 80 && red < 80);

        // Nothing lies behind it where the picture begins further down.
        let lower = CanvasArea { y: 60., ..area };
        let glass = frosted(&picture, (640, 400), lower, (1280., 42.));
        let dark = |color: &[u8]| color.iter().all(|value| (70..90).contains(value));
        assert!(glass.pixels().all(|pixel| dark(&pixel.0[..3])));
    }
}
