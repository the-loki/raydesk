//! The icon in the tray of the desktop. It shows whether this machine is shared, and its menu
//! does what needs no window.

#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod platform;

pub(crate) use platform::Tray;

/// What someone asked for outside the main window, in the tray or by starting the program again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Request {
    Open,
    ToggleSharing,
    Quit,
    /// The desktop shows the icon, or stopped showing it.
    TrayShown(bool),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum TrayState {
    /// This machine has not been enrolled, so there is nothing to share.
    #[default]
    NotEnrolled,
    NotShared,
    Shared,
    Controlled(String),
}

impl TrayState {
    fn is_shared(&self) -> bool {
        matches!(self, Self::Shared | Self::Controlled(_))
    }

    fn summary(&self) -> String {
        match self {
            Self::NotEnrolled | Self::NotShared => t!("tray.not_shared").into(),
            Self::Shared => t!("tray.shared").into(),
            Self::Controlled(user) => t!("tray.controlled", user = user).into(),
        }
    }

    fn dot(&self) -> Option<[u8; 3]> {
        match self {
            Self::NotEnrolled | Self::NotShared => None,
            Self::Shared => Some([0x58, 0xc2, 0x6b]),
            Self::Controlled(_) => Some([0xcf, 0x42, 0x38]),
        }
    }
}

const ICON_SIZE: u32 = 64;

/// The logo as RGBA pixels, with a dot in its corner while this machine is shared.
fn icon(state: &TrayState) -> Vec<u8> {
    let logo = image::load_from_memory(include_bytes!("../../../../web/logo.png"))
        .expect("the logo is a valid image");
    let filter = image::imageops::FilterType::Triangle;
    let mut icon = image::imageops::resize(&logo.to_rgba8(), ICON_SIZE, ICON_SIZE, filter);
    if let Some([r, g, b]) = state.dot() {
        const RADIUS: f32 = 15.;
        let center = ICON_SIZE as f32 - RADIUS - 1.;
        for (x, y, pixel) in icon.enumerate_pixels_mut() {
            let distance = (x as f32 + 0.5 - center).hypot(y as f32 + 0.5 - center);
            if distance <= RADIUS - 3. {
                *pixel = image::Rgba([r, g, b, 0xff]);
            } else if distance <= RADIUS {
                *pixel = image::Rgba([0x14, 0x14, 0x16, 0xff]);
            }
        }
    }
    icon.into_raw()
}

#[cfg(test)]
mod tests {
    use super::{ICON_SIZE, TrayState, icon};

    #[test]
    fn the_icon_tells_idle_shared_and_controlled_apart() {
        let shown = [
            TrayState::NotShared,
            TrayState::Shared,
            TrayState::Controlled("alice".into()),
        ]
        .map(|state| icon(&state));
        assert!(
            shown
                .iter()
                .all(|pixels| pixels.len() == (ICON_SIZE * ICON_SIZE * 4) as usize)
        );
        assert!(shown[0] != shown[1] && shown[1] != shown[2] && shown[0] != shown[2]);
        assert_eq!(icon(&TrayState::NotEnrolled), shown[0]);
    }
}
