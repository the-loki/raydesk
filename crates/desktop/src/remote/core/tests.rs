use super::{
    EDGE_MARGIN, FAB_DEFAULT_ORIGIN, FAB_SIZE, KeyModifiers, KeyPress, MENU_EST_HEIGHT, MENU_WIDTH,
    PointerButton, SessionCore, SessionOverlay, SessionPopover, Viewport, key_code, wheel_steps,
};
use crate::{surface::CanvasArea, theme::PALETTE};
use gpui::point;
use raydesk_client::{platform::Input, viewer::Transfer};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

fn windowed_viewport() -> Viewport {
    Viewport {
        width: 800.0,
        height: 600.0,
        scale_factor: 1.0,
        fullscreen: false,
    }
}

fn fullscreen_viewport() -> Viewport {
    Viewport {
        width: 1920.0,
        height: 1080.0,
        scale_factor: 1.0,
        fullscreen: true,
    }
}

#[test]
fn external_file_drag_yields_direct_surface_and_restores_on_leave_or_drop() {
    let now = Instant::now();
    let vp = windowed_viewport();
    let mut core = SessionCore::new("Studio Linux");
    assert!(core.direct_surface_placement(vp, now).is_none());

    core.on_ready(false);
    assert!(core.on_frame(800, 600));
    assert!(!core.on_frame(800, 600));
    let placement = core.direct_surface_placement(vp, now).unwrap();
    assert_eq!(
        placement.area,
        CanvasArea {
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 600.0
        }
    );
    let fab = placement.fab_overlay.expect("floating emblem overlay");
    assert_eq!(
        (fab.x, fab.y, fab.size),
        (FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN, FAB_SIZE)
    );

    assert!(core.on_file_drag_hover());
    assert!(!core.on_file_drag_hover());
    assert!(core.direct_surface_placement(vp, now).is_none());

    assert!(core.on_file_drag_leave());
    assert!(core.direct_surface_placement(vp, now).is_some());

    assert!(core.on_file_drag_hover());
    assert!(core.direct_surface_placement(vp, now).is_none());
    let expected = PathBuf::from("/tmp/report.pdf");
    let uploads = core.on_file_drop(std::slice::from_ref(&expected), now);
    assert!(matches!(uploads.as_slice(), [Transfer::Upload(p)] if p == &expected));
    assert!(core.direct_surface_placement(vp, now).is_some());
}

#[test]
fn silent_paste_pulses_fab_without_yielding_direct_surface_while_toasts_yield_and_expire() {
    let t0 = Instant::now();
    let win = windowed_viewport();
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);
    core.on_frame(800, 600);

    // Silent Ctrl+V progress and completion pulse the FAB dot without yielding direct video.
    let (Some(paste_id), _) = core.begin_clipboard_push(true).unwrap() else {
        panic!("expected paste token");
    };
    core.on_transfer_progress("clipboard.txt".into(), 15, 15, true, t0);
    let p = core.direct_surface_placement(win, t0).unwrap();
    assert_eq!(p.fab_overlay.unwrap().status_rgb, PALETTE.status_online_fg);
    assert!(core.on_clipboard_ready(paste_id, true, t0));
    assert!(core.direct_surface_placement(win, t0).is_some());
    assert_eq!(
        core.next_wake_at(t0),
        Some(t0 + Duration::from_millis(1500))
    );

    // Large silent clipboard payloads yield during transfer and immediately resume on ready.
    let (Some(big_id), _) = core.begin_clipboard_push(true).unwrap() else {
        panic!("expected paste token");
    };
    core.on_transfer_progress("image.png".into(), 512 * 1024, 512 * 1024, true, t0);
    assert!(core.direct_surface_placement(win, t0).is_none());
    assert!(core.on_clipboard_ready(big_id, true, t0));
    assert!(core.direct_surface_placement(win, t0).is_some());

    // Explicit corner toast yields direct surface until its 3.5s TTL expires.
    core.show_toast("传输完成", false, t0);
    assert!(core.direct_surface_placement(win, t0).is_none());
    assert!(
        core.direct_surface_placement(win, t0 + Duration::from_millis(3499))
            .is_none()
    );

    let deadline = t0 + Duration::from_millis(3500);
    assert!(core.tick(deadline));
    assert_eq!(core.active_toast(deadline), None);
    assert!(core.direct_surface_placement(win, deadline).is_some());
}

#[test]
fn a_failed_transfer_stays_readable_while_the_next_file_is_already_moving() {
    let t0 = Instant::now();
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);
    core.on_transfer_progress("a.pdf".into(), 5, 10, true, t0);
    assert_eq!(core.visible_progress(t0).unwrap().name, "a.pdf");

    core.on_transfer_error("无法读取 a.pdf".into(), t0);
    core.on_transfer_progress("b.pdf".into(), 1, 10, true, t0);
    assert_eq!(core.active_toast(t0), Some(("无法读取 a.pdf", true)));
    assert!(core.visible_progress(t0).is_none());

    let later = t0 + Duration::from_secs(4);
    core.tick(later);
    assert_eq!(core.visible_progress(later).unwrap().name, "b.pdf");
}

#[test]
fn free_form_fab_drag_clamps_across_resizes_and_stepped_popovers_arbitrate_direct_surface() {
    let t0 = Instant::now();
    let full = fullscreen_viewport();
    let win = windowed_viewport();
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);
    core.on_frame(1920, 1080);

    // Performance bar defaults OFF; toggling it yields direct surface cleanly.
    assert!(!core.is_perf_bar_visible());
    assert!(
        core.direct_surface_placement(full, t0)
            .unwrap()
            .fab_overlay
            .unwrap()
            .fullscreen_quiet
    );
    core.toggle_perf_bar();
    assert!(core.is_perf_bar_visible());
    assert!(core.direct_surface_placement(full, t0).is_none());
    core.toggle_perf_bar();
    assert!(core.direct_surface_placement(full, t0).is_some());

    // Clicking FAB opens ONLY the compact menu; feature popovers are mutually exclusive.
    core.toggle_menu();
    assert_eq!(core.overlay(), SessionOverlay::Menu { popover: None });
    assert!(core.direct_surface_placement(win, t0).is_none());
    assert!(!core.toggle_popover(SessionPopover::Keys));
    assert_eq!(
        core.overlay(),
        SessionOverlay::Menu {
            popover: Some(SessionPopover::Keys)
        }
    );
    assert!(!core.toggle_popover(SessionPopover::Clipboard));
    assert_eq!(
        core.overlay(),
        SessionOverlay::Menu {
            popover: Some(SessionPopover::Clipboard)
        }
    );
    assert!(core.toggle_popover(SessionPopover::Files));
    assert_eq!(
        core.overlay(),
        SessionOverlay::Menu {
            popover: Some(SessionPopover::Files)
        }
    );

    // Stepped Escape closes active feature popover first, then compact menu.
    assert!(core.dismiss_step());
    assert_eq!(core.overlay(), SessionOverlay::Menu { popover: None });
    assert!(core.dismiss_step());
    assert_eq!(core.overlay(), SessionOverlay::None);
    assert!(!core.dismiss_step());
    assert!(core.direct_surface_placement(win, t0).is_some());

    // Movement <= 4px is treated as a click (toggles menu, does not move FAB).
    core.begin_fab_press(point(25.0, 25.0), win);
    assert!(!core.update_fab_drag(point(28.0, 27.0), win));
    assert!(!core.is_dragging_fab());
    assert!(core.end_fab_press(point(28.0, 27.0), win));
    assert!(core.is_menu_open());
    assert_eq!(
        core.fab_origin(win),
        point(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN)
    );

    // Movement > 4px enters free-form drag, closes menu, preserves pointer offset, and clamps.
    core.begin_fab_press(point(25.0, 25.0), win);
    assert!(core.update_fab_drag(point(425.0, 285.0), win));
    assert!(core.is_dragging_fab());
    assert_eq!(core.overlay(), SessionOverlay::None);
    assert!(core.direct_surface_placement(win, t0).is_none());
    assert!(core.end_fab_press(point(425.0, 285.0), win));
    assert!(!core.is_dragging_fab());
    assert_eq!(core.fab_origin(win), point(412.0, 272.0));
    let moved = core
        .direct_surface_placement(win, t0)
        .unwrap()
        .fab_overlay
        .unwrap();
    assert_eq!((moved.x, moved.y), (412.0, 272.0));

    // Dragging past bottom-right corner clamps cleanly inside 8px margin.
    core.begin_fab_press(point(420.0, 280.0), win);
    assert!(core.update_fab_drag(point(1400.0, 1200.0), win));
    assert!(core.end_fab_press(point(1400.0, 1200.0), win));
    assert_eq!(
        core.fab_origin(win),
        point(
            800.0 - FAB_SIZE - EDGE_MARGIN,
            600.0 - FAB_SIZE - EDGE_MARGIN
        )
    );

    // Viewport shrink clamps fab_origin dynamically without losing bounds safety.
    let small = Viewport {
        width: 500.0,
        height: 400.0,
        ..win
    };
    assert_eq!(
        core.fab_origin(small),
        point(
            500.0 - FAB_SIZE - EDGE_MARGIN,
            400.0 - FAB_SIZE - EDGE_MARGIN
        )
    );
}

#[test]
fn overlay_layout_flips_menu_and_popover_cleanly_across_corners_and_narrow_viewports() {
    let mut core = SessionCore::new("Studio Linux");
    core.toggle_menu();
    core.toggle_popover(SessionPopover::Files);

    for (vw, vh) in [(1280.0, 800.0), (780.0, 520.0), (420.0, 380.0)] {
        let vp = Viewport {
            width: vw,
            height: vh,
            scale_factor: 1.0,
            fullscreen: false,
        };
        let (pop_w, pop_h) = core.popover_estimated_size(Some(SessionPopover::Files));
        for (fx, fy) in [
            (8.0, 8.0),
            (vw * 0.5, 8.0),
            (vw - 20.0, 8.0),
            (8.0, vh - 20.0),
            (vw * 0.5, vh * 0.5),
            (vw - 20.0, vh - 20.0),
        ] {
            core.fab_pos = point(fx, fy);
            let layout = core.compute_overlay_layout(vp);
            assert!(layout.fab.x >= EDGE_MARGIN && layout.fab.x + FAB_SIZE <= vw - EDGE_MARGIN);
            assert!(layout.fab.y >= EDGE_MARGIN && layout.fab.y + FAB_SIZE <= vh - EDGE_MARGIN);
            assert!(layout.menu.x >= EDGE_MARGIN && layout.menu.x + MENU_WIDTH <= vw - EDGE_MARGIN);
            assert!(
                layout.menu.y >= EDGE_MARGIN && layout.menu.y + MENU_EST_HEIGHT <= vh - EDGE_MARGIN
            );
            assert!(
                layout.popover.x >= EDGE_MARGIN && layout.popover.x + pop_w <= vw - EDGE_MARGIN
            );
            assert!(
                layout.popover.y >= EDGE_MARGIN && layout.popover.y + pop_h <= vh - EDGE_MARGIN
            );
        }
    }
}

#[test]
fn zero_chrome_canvas_clamps_pointer_coordinates_and_tracks_held_buttons() {
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);
    core.on_frame(800, 400);

    // Full 800x600 zero-bar canvas centers 800x400 video at y = 100.
    let vp = windowed_viewport();
    assert_eq!(
        core.canvas_area(vp),
        CanvasArea {
            x: 0.0,
            y: 100.0,
            width: 800.0,
            height: 400.0,
        }
    );

    assert!(matches!(
        core.pointer_move((-25.0, 40.0), vp),
        Some(Input::Move { x: 0, y: 0, seq: 1 })
    ));
    assert!(matches!(
        core.pointer_move((400.0, 300.0), vp),
        Some(Input::Move {
            x: 32768,
            y: 32768,
            seq: 2
        })
    ));
    assert!(matches!(
        core.pointer_move((950.0, 620.0), vp),
        Some(Input::Move {
            x: 65535,
            y: 65535,
            seq: 3
        })
    ));

    assert!(
        core.pointer_button((400.0, 300.0), PointerButton::Left, false, vp)
            .is_none()
    );
    assert!(matches!(
        core.pointer_button((400.0, 300.0), PointerButton::Left, true, vp),
        Some(Input::Button {
            button: 0,
            down: true,
            ..
        })
    ));
    assert!(matches!(
        core.pointer_button((400.0, 300.0), PointerButton::Left, false, vp),
        Some(Input::Button {
            button: 0,
            down: false,
            ..
        })
    ));
}

#[test]
fn smart_paste_distinguishes_remote_copy_and_cancels_delayed_paste_on_focus_loss() {
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);
    let ctrl = KeyModifiers {
        control: true,
        ..Default::default()
    };

    assert!(core.is_local_paste("v", ctrl));
    let (Some(paste_token), _) = core.begin_clipboard_push(true).unwrap() else {
        panic!("expected paste token");
    };
    assert!(core.should_synthesize_paste(paste_token, true));

    assert!(matches!(core.reset_inputs(), Some(Input::Reset)));
    assert!(!core.should_synthesize_paste(paste_token, true));

    let _ = core.key_event("c", ctrl, true);
    assert!(!core.is_local_paste("v", ctrl));
    let _ = core.reset_inputs();
    assert!(core.is_local_paste("v", ctrl));
}

#[test]
fn holding_a_key_the_session_menu_handled_does_not_repeat_into_the_remote() {
    let plain = KeyModifiers::default();
    let chord = KeyModifiers {
        control: true,
        shift: true,
        ..plain
    };
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);
    core.toggle_popover(SessionPopover::Keys);

    // X11 repeats arrive as fresh presses, Wayland repeats are marked as held.
    assert!(matches!(
        core.press_key("escape", plain, false),
        KeyPress::Handled
    ));
    assert_eq!(core.overlay(), SessionOverlay::Menu { popover: None });
    for held in [false, true, false, true] {
        assert!(matches!(
            core.press_key("escape", plain, held),
            KeyPress::Handled
        ));
    }
    assert_eq!(core.overlay(), SessionOverlay::Menu { popover: None });
    core.release_key("escape", plain);

    assert!(matches!(
        core.press_key("escape", plain, false),
        KeyPress::Handled
    ));
    assert_eq!(core.overlay(), SessionOverlay::None);
    core.release_key("escape", plain);
    let KeyPress::Remote(sent) = core.press_key("escape", plain, false) else {
        panic!("a new press with no menu open belongs to the remote");
    };
    assert!(matches!(sent.as_slice(), [Input::Key { code, down: true }] if code == "Escape"));
    let released = core.release_key("escape", plain);
    assert!(matches!(released.as_slice(), [Input::Key { code, down: false }] if code == "Escape"));

    assert!(matches!(
        core.press_key("m", chord, false),
        KeyPress::Handled
    ));
    assert!(matches!(
        core.press_key("m", chord, true),
        KeyPress::Handled
    ));
    assert!(matches!(
        core.press_key("m", chord, false),
        KeyPress::Handled
    ));
    assert!(core.is_perf_bar_visible());

    // Losing focus hides the release, so the next press counts as new.
    core.reset_inputs();
    core.press_key("m", chord, false);
    assert!(!core.is_perf_bar_visible());
}

#[test]
fn fine_scroll_accumulates_into_wheel_ticks() {
    let mut remainder = 0.;
    for _ in 0..7 {
        assert_eq!(wheel_steps(&mut remainder, -0.125), 0);
    }
    assert_eq!(wheel_steps(&mut remainder, -0.125), 1);
    assert_eq!(wheel_steps(&mut remainder, 2.25), -2);
    assert_eq!(wheel_steps(&mut remainder, 0.75), -1);
    assert_eq!(wheel_steps(&mut remainder, 99.), -8);
    assert_eq!(wheel_steps(&mut remainder, 0.), 0);
}

#[test]
fn key_mapping_includes_system_and_navigation_keys() {
    assert_eq!(key_code("printscreen").as_deref(), Some("PrintScreen"));
    assert_eq!(key_code("capslock").as_deref(), Some("CapsLock"));
    assert_eq!(key_code("contextmenu").as_deref(), Some("ContextMenu"));
    assert_eq!(key_code("f12").as_deref(), Some("F12"));
}
