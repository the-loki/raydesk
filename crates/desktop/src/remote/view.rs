use super::{Remote, core::Viewport, listener, queue_uploads};
use crate::{
    desk::Desk,
    frame::window_corner,
    surface::{CanvasArea, NativeSurface},
    theme::*,
    ui::*,
};
use gpui::{prelude::*, *};
use std::{sync::Arc, time::Instant};

/// Around a picture that does not fill the window.
const CANVAS: u32 = 0x0e0e10;

impl Remote {
    pub(crate) fn render(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Desk>,
        surface: &mut NativeSurface,
        last: Option<Arc<RenderImage>>,
    ) -> Div {
        let now = Instant::now();
        let viewport = Viewport::from_window(w);
        self.view.set_room(self.core.room(viewport));
        if !w.is_window_hovered() {
            surface.hide_pointer(false);
        }
        if self.core.is_drag_active() && !cx.has_active_drag() {
            self.core.on_file_drag_leave();
        }
        let picture = self.core.has_picture();
        let placement = self.core.direct_surface_placement(viewport, now);
        let direct = picture && surface.sync_render(placement, &|| self.last_pixels());
        self.show_rows(self.core.window_rows(viewport, direct), w, cx);

        let canvas_el = div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded(window_corner(w))
            .bg(rgb(CANVAS))
            .when(picture, |el| {
                el.child(self.render_picture(self.core.canvas_area(viewport), cx))
            })
            .when(!picture, |el| el.child(self.render_waiting(last, cx)))
            .on_drop(listener(cx, |r, paths: &ExternalPaths, _, cx| {
                let now = Instant::now();
                let uploads = r.core.on_file_drop(&paths.0, now);
                let files = r.view.files.clone();
                cx.spawn(async move |_, _| queue_uploads(files, uploads).await)
                    .detach();
                r.keep_time(now, cx);
                true
            }));

        let mut view = div()
            .size_full()
            .relative()
            .rounded(window_corner(w))
            .bg(rgb(CANVAS))
            .on_drag_move::<ExternalPaths>(listener(cx, |r, _, _, _| r.core.on_file_drag_hover()))
            .on_file_drop_exit(listener(cx, |r, _, _, _| r.core.on_file_drag_leave()))
            .on_mouse_move(listener(cx, |r, e: &MouseMoveEvent, w, _| {
                let pointer = e.position.map(f32::from);
                r.core.update_fab_drag(pointer, Viewport::from_window(w))
            }))
            .on_mouse_up(
                MouseButton::Left,
                listener(cx, |r, e, w, _| r.release_fab(e, w)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                listener(cx, |r, e, w, _| r.release_fab(e, w)),
            )
            .child(canvas_el);

        if self.core.is_drag_active() {
            view = view.child(deferred(render_drop_overlay()).with_priority(75));
        }

        if picture && self.core.is_perf_bar_visible() {
            view = view.child(deferred(self.render_perf_bar(viewport, w, cx)).with_priority(50));
        }

        if picture {
            let drawn_above = direct && surface.draws_button();
            let fab = self.render_fab(viewport, direct, drawn_above, cx);
            view = view.child(deferred(fab).with_priority(75));
        }

        if self.core.is_menu_open() {
            let layout = self.core.compute_overlay_layout(viewport);
            let menu = self.render_menu(viewport.fullscreen, layout, cx);
            view = view.child(deferred(appear("menu", menu)).with_priority(70));
            if let Some(popover) = self.core.active_popover() {
                let list = self.render_popover(popover, layout, cx);
                view = view.child(deferred(appear("popover", list)).with_priority(72));
            }
        }

        if let Some(notice) = self.render_notice(viewport, now) {
            view = view.child(deferred(notice).with_priority(60));
        }

        if self.core.is_captured() {
            view = view.child(deferred(Self::render_captured_mouse(cx)).with_priority(80));
        }

        view
    }

    /// The remote picture and the mouse input it takes.
    fn render_picture(&self, area: CanvasArea, cx: &Context<Desk>) -> Stateful<Div> {
        let picture = div()
            .id("remote-picture")
            // It shows the remote pointer already.
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(cx.listener(|s, over: &bool, w, _| {
                // The last known position stays inside after the pointer has left the window.
                let r = s.remote.as_ref();
                let hidden = r.is_some_and(|r| *over || r.core.is_captured());
                let hidden = hidden && w.is_window_hovered();
                s.surface.hide_pointer(hidden);
            }))
            .absolute()
            .left(px(area.x))
            .top(px(area.y))
            .w(px(area.width))
            .h(px(area.height))
            .when_some(self.image.clone(), |el, rows| {
                let part = rows.size(0).height.0 as f32 / self.core.dimensions().1 as f32;
                el.child(
                    img(rows)
                        .w_full()
                        .h(px(area.height * part))
                        .object_fit(ObjectFit::Fill),
                )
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
                s.follow_mouse(w, cx);
                if let Some(r) = &mut s.remote {
                    if r.core.is_fab_pressed() {
                        return;
                    }
                    if r.core.on_file_drag_leave() {
                        cx.notify();
                    }
                    let viewport = Viewport::from_window(w);
                    if let Some(ev) = r
                        .core
                        .pointer_move((f32::from(e.position.x), f32::from(e.position.y)), viewport)
                    {
                        r.send(ev);
                    }
                    if r.core.follows_pointer(viewport) {
                        cx.notify();
                    }
                    s.surface.hide_pointer(true);
                }
            }));
        takes_clicks(picture, cx)
    }

    /// Buttons and wheel go to the other computer from anywhere in the window.
    fn render_captured_mouse(cx: &Context<Desk>) -> Stateful<Div> {
        let all = div().id("captured-mouse").occlude().absolute().inset_0();
        takes_clicks(all, cx)
    }

    /// The last picture of the computer, dimmed, until a new one arrives.
    fn render_waiting(&self, last: Option<Arc<RenderImage>>, cx: &Context<Desk>) -> Div {
        let state = if self.core.is_ready() {
            t!("session.waiting_remote")
        } else {
            t!("session.waiting_host")
        };
        div()
            .size_full()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .children(last.map(|last| {
                img(last)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .opacity(0.16)
            }))
            .child(
                col()
                    .relative()
                    .items_center()
                    .child(text(15., VEIL_INK, self.core.name().to_owned()).line_height(px(22.)))
                    .child(
                        text(12., VEIL_INK_SOFT, state)
                            .line_height(px(18.))
                            .mt(px(2.)),
                    )
                    .child(
                        button(
                            "cancel-session",
                            t!("dialog.cancel"),
                            Look::Plain,
                            cx,
                            |s, _, cx| s.disconnect(cx),
                        )
                        .mt(px(16.))
                        .min_w(px(64.)),
                    ),
            )
    }
}

/// Passes the buttons and the wheel over this element on to the other computer.
fn takes_clicks(el: Stateful<Div>, cx: &Context<Desk>) -> Stateful<Div> {
    el.on_any_mouse_down(listener(cx, |r, e: &MouseDownEvent, w, _| {
        r.pointer_button(e.position, e.button, true, w)
    }))
    .capture_any_mouse_up(listener(cx, |r, e: &MouseUpEvent, w, _| {
        r.pointer_button(e.position, e.button, false, w)
    }))
    .map(|mut el| {
        for button in MouseButton::all() {
            el = el.on_mouse_up_out(
                button,
                listener(cx, |r, e: &MouseUpEvent, w, _| {
                    r.pointer_button(e.position, e.button, false, w)
                }),
            );
        }
        el
    })
    .on_scroll(listener(cx, |r, e: &ScrollEvent, w, _| {
        // GPUI reports three lines per wheel detent on Linux.
        let delta = match e.delta {
            ScrollDelta::Lines(p) => (p.x / 3.0, p.y / 3.0),
            ScrollDelta::Pixels(p) => (f32::from(p.x) / 60.0, f32::from(p.y) / 60.0),
        };
        if let Some(ev) = r.core.pointer_wheel(
            (f32::from(e.position.x), f32::from(e.position.y)),
            delta,
            Viewport::from_window(w),
        ) {
            r.send(ev);
        }
        false
    }))
}

fn render_drop_overlay() -> Stateful<Div> {
    div()
        .id("drop-overlay")
        .absolute()
        .inset(px(10.))
        .rounded(px(CORNER))
        .border_1()
        .border_color(rgb(BRAND))
        .bg(rgba(VEIL))
        .flex()
        .items_center()
        .justify_center()
        .child(
            row()
                .gap(px(9.))
                .child(icon("upload", 15., BRAND))
                .child(text(13., VEIL_INK, t!("session.drop_files")).pb(px(1.))),
        )
}
