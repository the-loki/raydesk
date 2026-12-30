use super::{Remote, core::Viewport, queue_uploads};
use crate::{desk::Desk, surface::NativeSurface, theme::*, ui::*};
use gpui::{prelude::*, *};
use std::{sync::Arc, time::Instant};

impl Remote {
    pub(crate) fn render(
        &mut self,
        w: &Window,
        cx: &Context<Desk>,
        surface: &mut NativeSurface,
    ) -> Div {
        let pal = palette();
        let now = Instant::now();
        let viewport = Viewport::from_window(w);
        if self.core.is_drag_active() && !cx.has_active_drag() {
            self.core.on_file_drag_leave();
        }
        let picture = self.core.has_picture();
        let placement = self.core.direct_surface_placement(viewport, now);
        let direct = picture && surface.sync_render(placement, self.pixels.as_ref());
        if picture
            && !direct
            && self.image.is_none()
            && let Some(bytes) = &self.pixels
        {
            let (width, height) = self.core.dimensions();
            if let Some(pix) = image::RgbaImage::from_raw(width, height, bytes.to_vec()) {
                self.image = Some(Arc::new(RenderImage::new(vec![image::Frame::new(pix)])));
            }
        }

        let area = self.core.canvas_area(viewport);
        let canvas_el = div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(pal.bg_canvas))
            .when(picture, |el| {
                el.child(
                    div()
                        .w(px(area.width))
                        .h(px(area.height))
                        .when_some(self.image.clone(), |el, pic| {
                            el.child(img(pic).size_full().object_fit(ObjectFit::Fill))
                        })
                        .on_any_mouse_down(cx.listener(|s, e: &MouseDownEvent, w, cx| {
                            if let Some(r) = &mut s.remote {
                                r.handle_pointer_button(e.position, e.button, true, w, cx);
                            }
                        }))
                        .capture_any_mouse_up(cx.listener(|s, e: &MouseUpEvent, w, cx| {
                            if let Some(r) = &mut s.remote {
                                r.handle_pointer_button(e.position, e.button, false, w, cx);
                            }
                        }))
                        .map(|mut el| {
                            for button in
                                [MouseButton::Left, MouseButton::Middle, MouseButton::Right]
                            {
                                el = el.on_mouse_up_out(
                                    button,
                                    cx.listener(|s, e: &MouseUpEvent, w, cx| {
                                        if let Some(r) = &mut s.remote {
                                            r.handle_pointer_button(
                                                e.position, e.button, false, w, cx,
                                            );
                                        }
                                    }),
                                );
                            }
                            el
                        })
                        .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, cx| {
                            if cx.has_active_drag() {
                                if let Some(r) = &mut s.remote
                                    && r.core.on_file_drag_hover()
                                {
                                    cx.notify();
                                }
                                return;
                            }
                            if let Some(r) = &mut s.remote {
                                if r.core.is_fab_pressed() {
                                    return;
                                }
                                if r.core.on_file_drag_leave() {
                                    cx.notify();
                                }
                                if let Some(ev) = r.core.pointer_move(
                                    (f32::from(e.position.x), f32::from(e.position.y)),
                                    Viewport::from_window(w),
                                ) {
                                    r.send(ev);
                                }
                            }
                        }))
                        .on_scroll(cx.listener(|s, e: &ScrollEvent, w, _| {
                            let Some(r) = &mut s.remote else { return };
                            // GPUI reports three lines per wheel detent on Linux.
                            let delta = match e.delta {
                                ScrollDelta::Lines(p) => (p.x / 3.0, p.y / 3.0),
                                ScrollDelta::Pixels(p) => {
                                    (f32::from(p.x) / 60.0, f32::from(p.y) / 60.0)
                                }
                            };
                            if let Some(ev) = r.core.pointer_wheel(
                                (f32::from(e.position.x), f32::from(e.position.y)),
                                delta,
                                Viewport::from_window(w),
                            ) {
                                r.send(ev);
                            }
                        })),
                )
            })
            .when(!picture, |el| {
                el.child(
                    col()
                        .w(px(268.))
                        .p(px(20.))
                        .rounded(px(14.))
                        .bg(rgb(pal.bg_hud_solid))
                        .border_1()
                        .border_color(rgba(pal.border_strong))
                        .shadow(hud_shadow())
                        .items_center()
                        .gap(px(10.))
                        .child(brand_emblem(40., 10.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pal.text_primary))
                                .child(if self.core.is_ready() {
                                    "等待远端首帧…"
                                } else {
                                    "等待被控机授权…"
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(pal.text_secondary))
                                .child(self.core.name().to_owned()),
                        )
                        .child(
                            studio_button(
                                "cancel-session",
                                "取消连接",
                                None,
                                BtnKind::Secondary,
                                cx,
                                Desk::disconnect,
                            )
                            .mt(px(4.))
                            .h(px(30.)),
                        ),
                )
            })
            .on_drop(cx.listener(|s, paths: &ExternalPaths, _, cx| {
                if let Some(r) = &mut s.remote {
                    let now = Instant::now();
                    let uploads = r.core.on_file_drop(&paths.0, now);
                    let files = r.files.clone();
                    cx.spawn(async move |_, _| queue_uploads(files, uploads).await)
                        .detach();
                    r.schedule_wake(now, cx);
                    cx.notify();
                }
            }));

        let mut view = div()
            .size_full()
            .relative()
            .bg(rgb(pal.bg_canvas))
            .on_drag_move::<ExternalPaths>(cx.listener(|s, _, _, cx| {
                if let Some(r) = &mut s.remote
                    && r.core.on_file_drag_hover()
                {
                    cx.notify();
                }
            }))
            .on_file_drop_exit(cx.listener(|s, _, _, cx| {
                if let Some(r) = &mut s.remote
                    && r.core.on_file_drag_leave()
                {
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, cx| {
                if let Some(r) = &mut s.remote
                    && r.core.update_fab_drag(
                        point(f32::from(e.position.x), f32::from(e.position.y)),
                        Viewport::from_window(w),
                    )
                {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, e: &MouseUpEvent, w, cx| {
                    if let Some(r) = &mut s.remote
                        && r.core.end_fab_press(
                            point(f32::from(e.position.x), f32::from(e.position.y)),
                            Viewport::from_window(w),
                        )
                    {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, e: &MouseUpEvent, w, cx| {
                    if let Some(r) = &mut s.remote
                        && r.core.end_fab_press(
                            point(f32::from(e.position.x), f32::from(e.position.y)),
                            Viewport::from_window(w),
                        )
                    {
                        cx.notify();
                    }
                }),
            )
            .child(canvas_el);

        if self.core.is_drag_active() {
            view = view.child(
                deferred(
                    div()
                        .id("drop-overlay")
                        .absolute()
                        .inset(px(10.))
                        .rounded(px(12.))
                        .border_2()
                        .border_color(rgb(pal.ring_focus))
                        .bg(rgba(0x1e24338f))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            row()
                                .h(px(36.))
                                .px(px(14.))
                                .gap(px(8.))
                                .rounded_full()
                                .bg(rgba(pal.bg_hud_glass))
                                .border_1()
                                .border_color(rgba(pal.accent_border))
                                .shadow(hud_shadow())
                                .child(icon("icon/upload.svg", 14., pal.accent_text))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(pal.text_primary))
                                        .child("松开以发送至远端收件箱"),
                                ),
                        ),
                )
                .with_priority(75),
            );
        }

        if self.core.is_perf_bar_visible() {
            view = view.child(deferred(self.render_perf_bar(pal)).with_priority(50));
        }

        if picture {
            view = view
                .child(deferred(self.render_fab(viewport, now, direct, pal, cx)).with_priority(65));
        }

        if self.core.is_menu_open() {
            let layout = self.core.compute_overlay_layout(viewport);
            view = view.child(
                deferred(self.render_popup_menu(viewport, layout, pal, cx)).with_priority(70),
            );
            if let Some(popover) = self.core.active_popover() {
                view = view.child(
                    deferred(self.render_active_popover(popover, layout, pal, cx))
                        .with_priority(72),
                );
            }
        }

        if let Some(toast) = self.render_transfer_toast(viewport, now, pal) {
            view = view.child(deferred(toast).with_priority(60));
        }

        view
    }
}
