use super::{
    EDGE_MARGIN, Entry, FAB_DEFAULT_ORIGIN, FAB_SIZE, KeyModifiers, KeyPress, MENU_WIDTH,
    PointerButton, SessionCore, SessionOverlay, SessionPopover, StreamStats, Viewport, key_code,
    wheel_steps,
};
use crate::{
    remote::picture::{Choice, Setting},
    surface::CanvasArea,
};
use gpui::point;
use raydesk_client::{
    platform::Input,
    settings::{Fit, Mouse},
    video_settings::VideoReport,
    viewer::Transfer,
};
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
    let fab = placement.fab_overlay;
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
fn a_small_paste_leaves_the_video_alone_while_notices_cover_it_until_they_expire() {
    let t0 = Instant::now();
    let win = windowed_viewport();
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);
    core.on_frame(800, 600);

    let (paste_id, _) = core.begin_paste(t0).unwrap();
    core.on_transfer_progress("clipboard.txt".into(), 15, 15, true);
    assert!(core.direct_surface_placement(win, t0).is_some());
    assert!(!core.on_clipboard_ready(paste_id, true, t0).is_empty());
    assert!(core.direct_surface_placement(win, t0).is_some());
    assert!(!core.tick(core.next_wake_at(t0).unwrap()));

    // Large silent clipboard payloads yield during transfer and immediately resume on ready.
    let (big_id, _) = core.begin_paste(t0).unwrap();
    core.on_transfer_progress("image.png".into(), 512 * 1024, 512 * 1024, true);
    assert!(core.direct_surface_placement(win, t0).is_none());
    assert!(!core.on_clipboard_ready(big_id, true, t0).is_empty());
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
    core.on_transfer_progress("a.pdf".into(), 5, 10, true);
    assert_eq!(core.visible_progress(t0).unwrap().name, "a.pdf");

    core.on_transfer_error("无法读取 a.pdf".into(), t0);
    core.on_transfer_progress("b.pdf".into(), 1, 10, true);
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

    // Performance bar defaults OFF; toggling it keeps the direct surface.
    assert!(!core.is_perf_bar_visible());
    let opacity = |core: &SessionCore, viewport| {
        let placement = core.direct_surface_placement(viewport, t0).unwrap();
        placement.fab_overlay.opacity
    };
    assert!(opacity(&core, full) < 0.5 && opacity(&core, win) == 1.0);
    core.set_fab_hovered(true);
    assert_eq!(opacity(&core, full), 1.0);
    core.set_fab_hovered(false);
    core.toggle_perf_bar();
    assert!(core.is_perf_bar_visible());
    // The rows under the bar are the window's, the picture below them stays direct.
    let reserved = |core: &SessionCore| core.direct_surface_placement(full, t0).unwrap().reserved;
    assert_eq!(reserved(&core), 26.0);
    assert_eq!(core.window_rows(full, true), 26);
    assert_eq!(core.window_rows(full, false), 1080);
    core.toggle_perf_bar();
    assert_eq!(reserved(&core), 0.0);
    assert_eq!(core.window_rows(full, true), 0);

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
    let moved = core.direct_surface_placement(win, t0).unwrap().fab_overlay;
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
fn the_menu_offers_what_the_other_computer_lets_the_user_set() {
    let mut core = SessionCore::new("Studio Linux");
    let older = core.menu();
    let fit = Entry::Opens(SessionPopover::Picture(Setting::Fit));
    assert_eq!(older[1], [fit]);

    core.picture.on_report(VideoReport {
        screens: vec![(800, 600)],
        ..Default::default()
    });
    let menu = core.menu();
    assert_eq!(menu[1].len(), 5);
    assert_eq!(
        menu[1][0],
        Entry::Opens(SessionPopover::Picture(Setting::Screen))
    );
    assert_eq!(menu[3], [Entry::Disconnect]);
}

#[test]
fn the_menu_and_its_lists_stay_in_the_window_and_off_the_button() {
    let mut core = SessionCore::new("Studio Linux");
    core.toggle_menu();
    core.picture.on_report(VideoReport {
        screens: vec![(800, 600); 20],
        full_mouse: true,
        sound: true,
        ..Default::default()
    });
    for popover in [
        SessionPopover::Files,
        SessionPopover::Clipboard,
        SessionPopover::Keys,
        SessionPopover::Picture(Setting::Screen),
        SessionPopover::Picture(Setting::Fit),
    ] {
        core.toggle_popover(popover);
        let (list_width, list_height) = core.popover_size(popover);
        for (width, height) in [(1280.0, 800.0), (640.0, 432.0)] {
            let viewport = Viewport {
                width,
                height,
                scale_factor: 1.0,
                fullscreen: false,
            };
            for (x, y) in [
                (8.0, 8.0),
                (width * 0.5, 8.0),
                (width, 8.0),
                (8.0, height),
                (width * 0.5, height * 0.5),
                (width, height),
            ] {
                core.fab_pos = point(x, y);
                let fab = core.fab_origin(viewport);
                let layout = core.compute_overlay_layout(viewport);
                let inside = |at: gpui::Point<f32>, w: f32, h: f32| {
                    at.x >= EDGE_MARGIN
                        && at.y >= EDGE_MARGIN
                        && at.x + w <= width - EDGE_MARGIN
                        && at.y + h <= height - EDGE_MARGIN
                };
                assert!(inside(layout.menu, MENU_WIDTH, core.menu_height()));
                assert!(inside(layout.popover, list_width, list_height));
                assert!(
                    layout.menu.x >= fab.x + FAB_SIZE || layout.menu.x + MENU_WIDTH <= fab.x,
                    "the menu covers its button at {fab:?}"
                );
            }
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
fn a_captured_mouse_tells_how_far_it_has_moved_and_clicks_without_a_place() {
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);
    core.on_frame(800, 400);
    let vp = windowed_viewport();
    core.set_captured(true);
    assert!(core.pointer_move((400.0, 300.0), vp).is_none());
    assert!(matches!(
        core.mouse_moved((10.5, -3.0)),
        Some(Input::MoveBy {
            x: 10,
            y: -3,
            seq: 1
        })
    ));
    // Less than one step is kept for later.
    assert!(core.mouse_moved((0.25, 0.0)).is_none());
    assert!(matches!(
        core.mouse_moved((0.25, 0.0)),
        Some(Input::MoveBy { x: 11, .. })
    ));
    assert!(matches!(
        core.pointer_button((400.0, 300.0), PointerButton::Left, true, vp),
        Some(Input::ButtonBy {
            x: 11,
            y: -3,
            seq: 3,
            button: 0,
            down: true
        })
    ));
    assert!(matches!(
        core.pointer_wheel((400.0, 300.0), (0.0, 1.0), vp),
        Some(Input::Wheel { dx: 0, dy: -1 })
    ));

    core.set_captured(false);
    assert!(core.mouse_moved((5.0, 0.0)).is_none());
    assert!(matches!(
        core.pointer_button((400.0, 300.0), PointerButton::Left, false, vp),
        Some(Input::Button { down: false, .. })
    ));
}

#[test]
fn side_buttons_go_to_hosts_that_know_them_only() {
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);
    core.on_frame(800, 400);
    let vp = windowed_viewport();
    let press = |core: &mut SessionCore, button, down| match core.pointer_button(
        (400.0, 300.0),
        button,
        down,
        vp,
    ) {
        Some(Input::Button { button, .. }) => Some(button),
        None => None,
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!(press(&mut core, PointerButton::Back, true), None);
    core.picture.on_report(VideoReport {
        full_mouse: true,
        ..Default::default()
    });
    assert_eq!(press(&mut core, PointerButton::Back, false), None);
    assert_eq!(press(&mut core, PointerButton::Back, true), Some(3));
    assert_eq!(press(&mut core, PointerButton::Forward, true), Some(4));
    assert_eq!(press(&mut core, PointerButton::Back, false), Some(3));
}

#[test]
fn the_mouse_is_wanted_while_the_picture_is_all_there_is_to_control() {
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);
    core.picture.choose(Choice::Mouse(Mouse::Captured));
    core.picture.on_report(VideoReport {
        full_mouse: true,
        ..Default::default()
    });
    assert!(!core.wants_mouse());
    core.on_frame(800, 400);
    assert!(core.wants_mouse());
    let vp = windowed_viewport();
    core.toggle_menu();
    assert!(!core.wants_mouse());
    // A game would turn its view after the pointer on its way to the menu.
    assert!(core.pointer_move((400.0, 300.0), vp).is_none());
    core.toggle_menu();
    assert!(core.wants_mouse());

    // The pointer would take the logo along to where it is held.
    core.toggle_menu();
    core.begin_fab_press(point(20.0, 20.0), vp);
    core.update_fab_drag(point(200.0, 200.0), vp);
    assert!(!core.is_menu_open() && !core.wants_mouse());
    core.end_fab_press(point(200.0, 200.0), vp);
    assert!(core.wants_mouse());
}

#[test]
fn a_stretched_picture_fills_the_window_and_the_pointer_reaches_all_of_it() {
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);
    core.on_frame(800, 400);
    core.picture.choose(Choice::Fit(Fit::Stretch));
    let vp = windowed_viewport();
    let area = core.canvas_area(vp);
    assert_eq!(
        (area.x, area.y, area.width, area.height),
        (0., 0., 800., 600.)
    );
    assert!(matches!(
        core.pointer_move((400.0, 150.0), vp),
        Some(Input::Move {
            x: 32768,
            y: 16384,
            ..
        })
    ));
    let room = core.room(vp);
    assert_eq!((room.width, room.height, room.stretch), (800, 600, true));
}

#[test]
fn a_picture_in_its_original_size_follows_the_pointer_where_it_is_larger_than_the_window() {
    let now = Instant::now();
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);
    core.on_frame(1600, 400);
    core.picture.choose(Choice::Fit(Fit::Original));
    let vp = windowed_viewport();
    let at = |core: &mut SessionCore, x, y| {
        let sent = core.pointer_move((x, y), vp);
        let Some(Input::Move { x, y, .. }) = sent else {
            panic!("no movement");
        };
        let area = core.canvas_area(vp);
        ((area.x, area.y, area.width, area.height), (x, y))
    };
    assert_eq!(at(&mut core, 0.0, 100.0), ((0., 100., 1600., 400.), (0, 0)));
    assert_eq!(at(&mut core, 400.0, 300.0).0, (-400., 100., 1600., 400.));
    assert_eq!(
        at(&mut core, 800.0, 500.0),
        ((-800., 100., 1600., 400.), (65535, 65535))
    );
    assert!(core.follows_pointer(vp));
    // A surface of its own would reach out of the window.
    assert!(core.direct_surface_placement(vp, now).is_none());
    assert_eq!(core.room(vp).width, 0);

    let wide = fullscreen_viewport();
    assert!(!core.follows_pointer(wide));
    assert_eq!(core.canvas_area(wide).width, 1600.0);
    assert!(core.direct_surface_placement(wide, now).is_some());
    let dense = Viewport {
        scale_factor: 2.0,
        ..wide
    };
    assert_eq!(core.canvas_area(dense).width, 800.0);
}

#[test]
fn the_total_delay_needs_the_word_of_the_host_and_counts_the_network_one_way() {
    let mut core = SessionCore::new("Studio Linux");
    let stats = StreamStats {
        receive_ms: 3.0,
        decode_ms: 2.0,
        rtt_ms: Some(10.0),
        ..Default::default()
    };
    core.on_stats(stats, (800, 600));
    assert_eq!(core.total_delay(), None);
    core.picture.on_report(VideoReport {
        delay_ms: 8.0,
        ..Default::default()
    });
    assert_eq!(core.total_delay(), Some(18.0));
}

const CTRL: KeyModifiers = KeyModifiers {
    control: true,
    shift: false,
    alt: false,
    platform: false,
};

/// Keys as `+` for a press and `-` for a release.
fn keys(events: &[Input]) -> String {
    let name = |event: &Input| match event {
        Input::Key { code, down } => format!("{}{code}", if *down { '+' } else { '-' }),
        Input::Reset => "reset".into(),
        other => format!("{other:?}"),
    };
    events.iter().map(name).collect::<Vec<_>>().join(" ")
}

fn start_paste(core: &mut SessionCore, now: Instant) -> u64 {
    assert!(matches!(core.press_key("v", CTRL, false), KeyPress::Paste));
    core.begin_paste(now).unwrap().0
}

/// What of a key press reaches the other side at once.
fn press(core: &mut SessionCore, key: &str, mods: KeyModifiers) -> String {
    let KeyPress::Remote(events) = core.press_key(key, mods, false) else {
        panic!("{key} stayed here");
    };
    let sent: Vec<_> = events
        .into_iter()
        .flat_map(|event| core.in_order(event))
        .collect();
    keys(&sent)
}

#[test]
fn a_copy_by_mouse_there_is_pasted_there_until_the_focus_was_elsewhere() {
    let now = Instant::now();
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);
    core.on_remote_copied(true);
    assert_eq!(press(&mut core, "v", CTRL), "+ControlLeft +KeyV");
    core.reset_inputs();
    // Nothing is left to paste there.
    core.on_remote_copied(true);
    core.on_remote_emptied();
    // Whoever is elsewhere may copy something there before coming back.
    core.on_remote_copied(false);
    start_paste(&mut core, now);
}

#[test]
fn a_paste_takes_local_contents_until_something_is_copied_remotely() {
    let now = Instant::now();
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);
    let id = start_paste(&mut core, now);
    assert!(matches!(core.reset_inputs(), Some(Input::Reset)));
    assert!(core.on_clipboard_ready(id, true, now).is_empty());

    let terminal = KeyModifiers {
        shift: true,
        ..CTRL
    };
    for (key, mods) in [("c", CTRL), ("x", CTRL), ("c", terminal)] {
        let _ = core.key_event(key, mods, true);
        assert!(!core.is_local_paste("v", CTRL));
        let _ = core.reset_inputs();
        assert!(core.is_local_paste("v", CTRL));
    }

    assert!(matches!(
        core.press_key("v", terminal, false),
        KeyPress::Paste
    ));
    let id = core.begin_paste(now).unwrap().0;
    assert_eq!(
        keys(&core.on_clipboard_ready(id, true, now)),
        "reset +ControlLeft +ShiftLeft +KeyV -KeyV -ShiftLeft -ControlLeft"
    );
}

#[test]
fn keys_pressed_after_a_paste_follow_it() {
    let now = Instant::now();
    let plain = KeyModifiers::default();
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);

    let id = start_paste(&mut core, now);
    // Letting go of the key is not something typed after the paste.
    assert!(core.release_key("v", CTRL).is_empty());
    assert_eq!(press(&mut core, "v", CTRL), "");
    assert!(core.release_key("v", CTRL).is_empty());
    assert_eq!(press(&mut core, "enter", plain), "");
    // The application needs a moment to fetch what it pastes before it sees the next key.
    let ready = core.on_clipboard_ready(id, true, now);
    assert_eq!(keys(&ready), "reset +ControlLeft +KeyV -KeyV -ControlLeft");
    assert!(core.overdue_keys(now).is_empty());
    let next = core.next_wake_at(now).unwrap();
    assert!(next - now <= Duration::from_millis(200));
    assert_eq!(keys(&core.overdue_keys(next)), "+ControlLeft +KeyV -KeyV");
    assert_eq!(press(&mut core, "a", plain), "");
    let last = core.next_wake_at(next).unwrap();
    assert_eq!(keys(&core.overdue_keys(last)), "-ControlLeft +Enter +KeyA");
    assert_eq!(press(&mut core, "b", plain), "+KeyB");

    // Once the contents are there, the next paste may be of something newer.
    let id = start_paste(&mut core, last);
    core.on_clipboard_ready(id, true, last);
    for event in core.sync_modifiers(CTRL) {
        assert!(core.in_order(event).is_empty());
    }
    start_paste(&mut core, last);
}

#[test]
fn keys_wait_only_so_long_and_then_go_without_the_paste() {
    let start = Instant::now();
    let plain = KeyModifiers::default();
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);

    let id = start_paste(&mut core, start);
    press(&mut core, "v", CTRL);
    press(&mut core, "enter", plain);
    let end = core.next_wake_at(start).unwrap();
    assert!(core.overdue_keys(start).is_empty());
    assert_eq!(
        keys(&core.overdue_keys(end)),
        "+ControlLeft -ControlLeft +Enter"
    );
    assert!(core.on_clipboard_ready(id, true, end).is_empty());

    // Nobody typed during this one, so it still happens whenever it arrives.
    let id = start_paste(&mut core, start);
    assert!(core.overdue_keys(end).is_empty());
    assert!(!core.on_clipboard_ready(id, true, end).is_empty());
    assert!(core.overdue_keys(end + Duration::from_secs(1)).is_empty());

    let id = start_paste(&mut core, start);
    assert!(core.overdue_keys(end).is_empty());
    assert!(matches!(
        core.press_key("v", CTRL, false),
        KeyPress::Handled
    ));
    assert!(!core.on_clipboard_ready(id, true, end).is_empty());
    assert!(core.overdue_keys(end + Duration::from_secs(1)).is_empty());

    let id = start_paste(&mut core, start);
    assert!(core.overdue_keys(end).is_empty());
    assert_eq!(press(&mut core, "a", plain), "+KeyA");
    assert!(core.on_clipboard_ready(id, true, end).is_empty());
}

#[test]
fn a_click_or_an_error_ends_the_wait_for_a_paste() {
    let now = Instant::now();
    let plain = KeyModifiers::default();
    let mut core = SessionCore::new("Studio Linux");
    core.on_ready(false);
    core.on_frame(800, 600);

    let id = start_paste(&mut core, now);
    press(&mut core, "a", plain);
    let click = core
        .pointer_button((400., 300.), PointerButton::Left, true, windowed_viewport())
        .unwrap();
    let sent = core.in_order(click);
    assert_eq!(keys(&sent[..1]), "+KeyA");
    assert!(matches!(sent[1], Input::Button { down: true, .. }));
    assert!(core.on_clipboard_ready(id, true, now).is_empty());

    start_paste(&mut core, now);
    press(&mut core, "b", plain);
    assert_eq!(keys(&core.on_transfer_error("empty".into(), now)), "+KeyB");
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
