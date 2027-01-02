#[cfg(target_os = "linux")]
#[path = "selection.rs"]
mod selection;
#[cfg(target_os = "linux")]
#[path = "wayland.rs"]
pub(crate) mod wayland;
#[cfg(target_os = "linux")]
#[path = "x11.rs"]
mod x11;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct CanvasArea {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FabOverlay {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub radius: f32,
    pub opacity: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SurfacePlacement {
    pub area: CanvasArea,
    pub scale_factor: f32,
    pub source: (u32, u32),
    pub fab_overlay: FabOverlay,
    /// The height at the top of the window where it shows the picture itself, under its bar.
    pub reserved: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SurfaceRect {
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
    pub source: (u32, u32),
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn x11_fab_cutout_strips(
    rect: SurfaceRect,
    fab: FabOverlay,
    scale_factor: f32,
) -> Vec<(i16, i16, u16, u16)> {
    if scale_factor <= 0.0 || fab.size <= 0.0 {
        return Vec::new();
    }
    let fx = (fab.x * scale_factor).round() as i32 - i32::from(rect.x);
    let fy = (fab.y * scale_factor).round() as i32 - i32::from(rect.y);
    let fsize = (fab.size * scale_factor).round().max(1.0) as i32;
    let rw = i32::from(rect.width);
    let rh = i32::from(rect.height);
    if fx >= rw || fy >= rh || fx + fsize <= 0 || fy + fsize <= 0 {
        return Vec::new();
    }
    let r = (fab.radius * scale_factor)
        .round()
        .clamp(0.0, fsize as f32 * 0.5) as i32;

    let mut strips = Vec::new();
    let mut push_clipped = |x0: i32, y0: i32, w: i32, h: i32| {
        let cx0 = x0.max(0);
        let cy0 = y0.max(0);
        let cx1 = (x0 + w).min(rw);
        let cy1 = (y0 + h).min(rh);
        if cx1 > cx0 && cy1 > cy0 {
            strips.push((
                cx0 as i16,
                cy0 as i16,
                (cx1 - cx0) as u16,
                (cy1 - cy0) as u16,
            ));
        }
    };

    let inset_for_row = |dist_from_edge: i32| -> i32 {
        if r <= 0 || dist_from_edge >= r {
            return 0;
        }
        let dy = r as f32 - (dist_from_edge as f32 + 0.5);
        let dx = ((r * r) as f32 - dy * dy).max(0.0).sqrt();
        (r as f32 - dx).floor() as i32
    };

    for row in 0..r {
        let inset = inset_for_row(row);
        push_clipped(fx + inset, fy + row, fsize - 2 * inset, 1);
    }
    let mid_h = fsize - 2 * r;
    if mid_h > 0 {
        push_clipped(fx, fy + r, fsize, mid_h);
    }
    for row in 0..r {
        let inset = inset_for_row(r - 1 - row);
        push_clipped(fx + inset, fy + fsize - r + row, fsize - 2 * inset, 1);
    }
    strips
}

/// How many rows of the picture on the screen stay with the window. At least one is left.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn reserved_rows(
    placement: SurfacePlacement,
    rect: SurfaceRect,
    scale_factor: f32,
) -> u16 {
    let rows = (placement.reserved * scale_factor).ceil() - f32::from(rect.y);
    rows.clamp(0.0, f32::from(rect.height.max(1) - 1)) as u16
}

/// The parts of the picture where the window shows through.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn x11_cutout(
    placement: SurfacePlacement,
    rect: SurfaceRect,
) -> Vec<(i16, i16, u16, u16)> {
    let scale = placement.scale_factor;
    let mut strips = x11_fab_cutout_strips(rect, placement.fab_overlay, scale);
    let rows = reserved_rows(placement, rect, scale);
    if rows > 0 {
        strips.push((0, 0, rect.width, rows));
    }
    strips
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn wayland_rect(placement: SurfacePlacement) -> Option<SurfaceRect> {
    if placement.source.0 == 0 || placement.source.1 == 0 {
        return None;
    }
    let width = placement.area.width.round();
    let height = placement.area.height.round();
    if width < 1.0 || height < 1.0 {
        return None;
    }
    let x = placement.area.x.round();
    let y = placement.area.y.round();
    if !(f32::from(i16::MIN)..=f32::from(i16::MAX)).contains(&x)
        || !(f32::from(i16::MIN)..=f32::from(i16::MAX)).contains(&y)
    {
        return None;
    }
    Some(SurfaceRect {
        x: x as i16,
        y: y as i16,
        width: u16::try_from(width as u32).ok()?,
        height: u16::try_from(height as u32).ok()?,
        source: placement.source,
    })
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn x11_rect(placement: SurfacePlacement) -> Option<SurfaceRect> {
    let (src_w, src_h) = placement.source;
    if src_w == 0 || src_h == 0 || placement.scale_factor <= 0.0 {
        return None;
    }
    let px = |v: f32| (v * placement.scale_factor).round();
    let w_f = px(placement.area.width);
    let h_f = px(placement.area.height);
    if w_f < 1.0 || h_f < 1.0 {
        return None;
    }
    let width = w_f as u32;
    let height = h_f as u32;
    if (width, height) != (src_w, src_h)
        && ((width, height) != (2 * src_w, 2 * src_h)
            || raydesk_client::codec::frame_len(width, height).is_err())
    {
        return None;
    }
    let x = px(placement.area.x);
    let y = px(placement.area.y);
    if !(f32::from(i16::MIN)..=f32::from(i16::MAX)).contains(&x)
        || !(f32::from(i16::MIN)..=f32::from(i16::MAX)).contains(&y)
    {
        return None;
    }
    Some(SurfaceRect {
        x: x as i16,
        y: y as i16,
        width: u16::try_from(width).ok()?,
        height: u16::try_from(height).ok()?,
        source: placement.source,
    })
}

/// Hands out the picture that was shown last. It may have to be copied.
pub(crate) type LastPicture<'a> = dyn Fn() -> Option<bytes::Bytes> + 'a;

#[cfg(target_os = "linux")]
pub(crate) trait Presenter {
    fn frame(&mut self, placement: Option<SurfacePlacement>, image: &bytes::Bytes) -> bool;
    fn targets(&self) -> Option<[raydesk_client::codec::DisplayBuffer; 2]>;
    /// Keeps the picture at its place, or starts with the given one.
    fn render(&mut self, placement: Option<SurfacePlacement>, image: &LastPicture<'_>) -> bool;
    /// Whether the button over the picture is drawn here too, over that of the window.
    fn draws_button(&self) -> bool;
    fn hide_pointer(&mut self, hidden: bool);
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{LastPicture, Presenter, SurfacePlacement, selection, wayland, x11};
    use crate::mouse::{self, Hold, Moved};
    use bytes::Bytes;
    use gpui::{Platform, Window};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use raydesk_client::viewer::{Cause, Transfer, Viewer};
    use std::rc::Rc;

    #[derive(Default)]
    pub(crate) struct NativeClipboard {
        selection: Option<selection::Selection>,
    }

    impl NativeClipboard {
        pub(crate) fn poll(&mut self) {
            if let Some(selection) = &mut self.selection {
                selection.dispatch();
            }
        }

        pub(crate) fn read_selection(&mut self, cause: Cause) -> Option<Transfer> {
            self.selection.as_mut().and_then(|s| s.read(cause))
        }
    }

    #[derive(Default)]
    pub(crate) struct NativeSurface {
        wayland: Option<Rc<wayland::DisplayContext>>,
        presenter: Option<Box<dyn Presenter>>,
    }

    impl NativeSurface {
        pub(crate) fn ensure_attached(&mut self, w: &Window) {
            if self.presenter.is_none() {
                self.presenter = self
                    .wayland
                    .as_deref()
                    .and_then(|ctx| wayland::Output::new(w, ctx).ok().map(|o| Box::new(o) as _))
                    .or_else(|| x11::Output::new(w).map(|o| Box::new(o) as _));
            }
        }

        pub(crate) fn present_frame(
            &mut self,
            placement: Option<SurfacePlacement>,
            pixels: &Bytes,
            view: &Viewer,
        ) -> bool {
            self.presenter.as_mut().is_some_and(|p| {
                let shown = p.frame(placement, pixels);
                view.set_targets(p.targets());
                shown
            })
        }

        pub(crate) fn sync_render(
            &mut self,
            placement: Option<SurfacePlacement>,
            image: &LastPicture<'_>,
        ) -> bool {
            self.presenter
                .as_mut()
                .is_some_and(|p| p.render(placement, image))
        }

        pub(crate) fn draws_button(&self) -> bool {
            self.presenter.as_ref().is_some_and(|p| p.draws_button())
        }

        pub(crate) fn hide(&mut self) {
            if let Some(p) = &mut self.presenter {
                p.render(None, &|| None);
                p.hide_pointer(false);
            }
        }

        /// Hides the pointer of this computer. To be repeated for each of its movements.
        pub(crate) fn hide_pointer(&mut self, hidden: bool) {
            if let Some(p) = &mut self.presenter {
                p.hide_pointer(hidden);
            }
        }

        /// Keeps the pointer inside the window and reads how far the mouse moves.
        pub(crate) fn hold_mouse(&self, w: &Window, moved: Moved) -> anyhow::Result<Hold> {
            if let Some(ctx) = &self.wayland {
                let window = ctx.surface_of(w)?;
                return Ok(Hold::new(mouse::wayland::capture(ctx, &window, moved)?));
            }
            match HasWindowHandle::window_handle(w)?.as_raw() {
                RawWindowHandle::Xcb(window) => {
                    Ok(Hold::new(mouse::x11::capture(window.window.get(), moved)?))
                }
                _ => anyhow::bail!("expected an X11 window"),
            }
        }
    }

    pub(crate) fn connect_platform(
        w: &Window,
        platform: Rc<dyn Platform>,
    ) -> (NativeSurface, NativeClipboard) {
        let wayland = wayland::DisplayContext::connect(w, platform);
        let selection = wayland
            .as_deref()
            .and_then(|ctx| selection::Selection::new(ctx).ok());
        (
            NativeSurface {
                wayland,
                presenter: None,
            },
            NativeClipboard { selection },
        )
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::{LastPicture, SurfacePlacement};
    use crate::mouse::{Hold, Moved};
    use bytes::Bytes;
    use gpui::{Platform, Window};
    use raydesk_client::viewer::{Cause, Transfer, Viewer};
    use std::rc::Rc;

    #[derive(Default)]
    pub(crate) struct NativeClipboard;

    impl NativeClipboard {
        pub(crate) fn poll(&mut self) {}

        pub(crate) fn read_selection(&mut self, _: Cause) -> Option<Transfer> {
            None
        }
    }

    #[derive(Default)]
    pub(crate) struct NativeSurface {
        pointer_hidden: bool,
    }

    impl NativeSurface {
        pub(crate) fn ensure_attached(&mut self, _w: &Window) {}

        pub(crate) fn present_frame(
            &mut self,
            _placement: Option<SurfacePlacement>,
            _pixels: &Bytes,
            _view: &Viewer,
        ) -> bool {
            false
        }

        pub(crate) fn sync_render(
            &mut self,
            _placement: Option<SurfacePlacement>,
            _image: &LastPicture<'_>,
        ) -> bool {
            false
        }

        pub(crate) fn draws_button(&self) -> bool {
            false
        }

        pub(crate) fn hide(&mut self) {
            self.hide_pointer(false);
        }

        pub(crate) fn hide_pointer(&mut self, hidden: bool) {
            if self.pointer_hidden != hidden {
                self.pointer_hidden = hidden;
                // Windows counts these calls and applies them to this program's windows.
                #[cfg(windows)]
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::ShowCursor(i32::from(!hidden))
                };
            }
        }

        /// Keeps the pointer inside the window and reads how far the mouse moves.
        pub(crate) fn hold_mouse(&self, _w: &Window, _moved: Moved) -> anyhow::Result<Hold> {
            #[cfg(windows)]
            if let Ok(handle) = raw_window_handle::HasWindowHandle::window_handle(_w)
                && let raw_window_handle::RawWindowHandle::Win32(window) = handle.as_raw()
            {
                let window = window.hwnd.get() as windows_sys::Win32::Foundation::HWND;
                return Ok(Hold::new(crate::mouse::windows::capture(window, _moved)?));
            }
            anyhow::bail!("this window cannot hold the pointer")
        }
    }

    pub(crate) fn connect_platform(
        _w: &Window,
        _platform: Rc<dyn Platform>,
    ) -> (NativeSurface, NativeClipboard) {
        (NativeSurface::default(), NativeClipboard)
    }
}

pub(crate) use imp::{NativeClipboard, NativeSurface, connect_platform};

#[cfg(test)]
mod tests {
    use super::{
        CanvasArea, FabOverlay, NativeClipboard, NativeSurface, SurfacePlacement, SurfaceRect,
        reserved_rows, wayland_rect, x11_cutout, x11_fab_cutout_strips, x11_rect,
    };
    use raydesk_client::viewer::Cause;

    #[test]
    fn x11_surface_accepts_unscaled_odd_width_and_integer_doubled_geometry_only() {
        let unscaled = SurfacePlacement {
            area: CanvasArea {
                x: 0.0,
                y: 0.0,
                width: 800.0,
                height: 600.0,
            },
            scale_factor: 1.0,
            source: (800, 600),
            fab_overlay: FabOverlay::default(),
            reserved: 0.0,
        };
        assert_eq!(
            x11_rect(unscaled),
            Some(SurfaceRect {
                x: 0,
                y: 0,
                width: 800,
                height: 600,
                source: (800, 600),
            })
        );

        let odd_downscaled = SurfacePlacement {
            area: CanvasArea {
                x: 5.5,
                y: 0.0,
                width: 789.0,
                height: 592.0,
            },
            scale_factor: 1.0,
            source: (789, 592),
            fab_overlay: FabOverlay::default(),
            reserved: 0.0,
        };
        assert_eq!(
            x11_rect(odd_downscaled),
            Some(SurfaceRect {
                x: 6,
                y: 0,
                width: 789,
                height: 592,
                source: (789, 592),
            })
        );

        let doubled_hidpi = SurfacePlacement {
            area: CanvasArea {
                x: 0.0,
                y: 0.0,
                width: 800.0,
                height: 600.0,
            },
            scale_factor: 2.0,
            source: (800, 600),
            fab_overlay: FabOverlay::default(),
            reserved: 0.0,
        };
        assert_eq!(
            x11_rect(doubled_hidpi),
            Some(SurfaceRect {
                x: 0,
                y: 0,
                width: 1600,
                height: 1200,
                source: (800, 600),
            })
        );

        let fractional = SurfacePlacement {
            area: CanvasArea {
                x: 62.5,
                y: 0.0,
                width: 915.0,
                height: 686.0,
            },
            scale_factor: 1.0,
            source: (800, 600),
            fab_overlay: FabOverlay::default(),
            reserved: 0.0,
        };
        assert_eq!(x11_rect(fractional), None);

        let empty = SurfacePlacement {
            area: CanvasArea {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 600.0,
            },
            scale_factor: 1.0,
            source: (800, 600),
            fab_overlay: FabOverlay::default(),
            reserved: 0.0,
        };
        assert_eq!(x11_rect(empty), None);
    }

    #[test]
    fn x11_fab_cutout_strips_generate_symmetric_rounded_hole_at_arbitrary_positions_and_clip() {
        let rect = SurfaceRect {
            x: 0,
            y: 0,
            width: 800,
            height: 600,
            source: (800, 600),
        };
        let fab = FabOverlay {
            x: 12.0,
            y: 12.0,
            size: 36.0,
            radius: 10.0,
            opacity: 1.0,
        };
        let strips = x11_fab_cutout_strips(rect, fab, 1.0);
        assert_eq!(strips.len(), 21);
        assert_eq!(strips[0].1, 12);
        assert!(strips[0].2 < 36);
        assert_eq!(strips[10], (12, 22, 36, 16));
        assert_eq!(strips[20].1, 47);
        assert_eq!(strips[0].2, strips[20].2);

        // Arbitrary free-dragged coordinates in center-right and near bottom-right corner.
        let dragged = FabOverlay {
            x: 413.0,
            y: 287.0,
            ..fab
        };
        let dragged_strips = x11_fab_cutout_strips(rect, dragged, 1.0);
        assert_eq!(dragged_strips.len(), 21);
        assert_eq!(dragged_strips[10], (413, 297, 36, 16));

        // Partial overlap across letterbox margin clips cleanly to video rect bounds.
        let letterboxed = SurfaceRect {
            x: 100,
            y: 0,
            width: 600,
            height: 600,
            source: (600, 600),
        };
        let straddling = FabOverlay {
            x: 84.0,
            y: 40.0,
            ..fab
        };
        let partial = x11_fab_cutout_strips(letterboxed, straddling, 1.0);
        assert!(!partial.is_empty());
        assert!(partial.iter().all(|&(x, _, w, _)| x == 0 && w <= 20));

        assert!(x11_fab_cutout_strips(letterboxed, fab, 1.0).is_empty());

        let scaled = x11_fab_cutout_strips(
            SurfaceRect {
                x: 0,
                y: 0,
                width: 1600,
                height: 1200,
                source: (800, 600),
            },
            fab,
            2.0,
        );
        assert_eq!(scaled[20], (24, 44, 72, 32));
    }

    #[test]
    fn wayland_surface_uses_logical_subsurface_coordinates_for_arbitrary_viewport_scaling() {
        let fractional_hidpi = SurfacePlacement {
            area: CanvasArea {
                x: 62.4,
                y: 0.0,
                width: 914.7,
                height: 686.0,
            },
            scale_factor: 2.0,
            source: (800, 600),
            fab_overlay: FabOverlay::default(),
            reserved: 0.0,
        };
        assert_eq!(
            wayland_rect(fractional_hidpi),
            Some(SurfaceRect {
                x: 62,
                y: 0,
                width: 915,
                height: 686,
                source: (800, 600),
            })
        );

        let uninitialized_source = SurfacePlacement {
            area: CanvasArea {
                x: 0.0,
                y: 0.0,
                width: 800.0,
                height: 600.0,
            },
            scale_factor: 1.0,
            source: (0, 0),
            fab_overlay: FabOverlay::default(),
            reserved: 0.0,
        };
        assert_eq!(wayland_rect(uninitialized_source), None);
    }

    #[test]
    fn the_rows_under_the_performance_bar_stay_with_the_window() {
        let rect = |y, height| SurfaceRect {
            x: 0,
            y,
            width: 800,
            height,
            source: (800, 600),
        };
        let bar = SurfacePlacement {
            reserved: 34.0,
            scale_factor: 1.0,
            ..Default::default()
        };
        assert_eq!(reserved_rows(bar, rect(0, 600), 1.0), 34);
        assert_eq!(reserved_rows(bar, rect(0, 1200), 2.0), 68);
        assert_eq!(reserved_rows(bar, rect(20, 600), 1.0), 14);
        // The picture starts below the bar, or is hardly larger than it.
        assert_eq!(reserved_rows(bar, rect(50, 600), 1.0), 0);
        assert_eq!(reserved_rows(bar, rect(0, 30), 1.0), 29);
        let bare = SurfacePlacement::default();
        assert_eq!(reserved_rows(bare, rect(0, 600), 1.0), 0);
        assert!(x11_cutout(bare, rect(0, 600)).is_empty());
        assert_eq!(x11_cutout(bar, rect(0, 600)), [(0, 0, 800, 34)]);
    }

    #[test]
    fn detached_surface_and_clipboard_degrade_safely_when_unattached() {
        let mut clipboard = NativeClipboard::default();
        clipboard.poll();
        assert!(clipboard.read_selection(Cause::Menu).is_none());
        assert!(clipboard.read_selection(Cause::Paste(7)).is_none());

        let mut surface = NativeSurface::default();
        assert!(!surface.sync_render(None, &|| None));
        surface.hide_pointer(true);
        surface.hide();
    }
}
