//! Colors, measures and icons of every window.

use gpui::Styled as _;
use gpui::{
    Background, BoxShadow, Pixels, Svg, linear_color_stop, linear_gradient, point, px, rgb, rgba,
    svg,
};

pub const LAUNCHER_WIDTH: f32 = 640.0;
pub const LAUNCHER_HEIGHT: f32 = 432.0;
pub const LAUNCHER_MIN_WIDTH: f32 = 560.0;
pub const LAUNCHER_MIN_HEIGHT: f32 = 412.0;
/// Space between the edges of the window and what it shows.
pub const PAGE_MARGIN: f32 = 20.0;
/// The bar with the address of the other computer, and the one about this computer.
pub const TOP_HEIGHT: f32 = 50.0;
pub const DOCK_HEIGHT: f32 = 54.0;

/// How many pixels wide the last picture of a computer is kept.
pub const PICTURE_WIDTH: u32 = 480;

pub const PILL_WIDTH: f32 = 248.0;
pub const PILL_HEIGHT: f32 = 34.0;
pub const PILL_EXPANDED_HEIGHT: f32 = 66.0;

/// Under text that lies on a picture, which shines through. The text on it is brighter than
/// elsewhere, because the picture may be white.
pub const VEIL: u32 = 0x1414169c;
pub const VEIL_INK: u32 = 0xf6f6f8;
pub const VEIL_INK_SOFT: u32 = 0xcdcdd2;

pub const FONT_UI: &str = if cfg!(windows) {
    "Microsoft YaHei UI"
} else {
    "Noto Sans CJK SC"
};

pub const FONT_MONO: &str = if cfg!(windows) {
    "Consolas"
} else {
    "DejaVu Sans Mono"
};

/// Solid colors are `0xRRGGBB`. Lines, veils and shades are `0xRRGGBBAA`.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// What is typed or chosen from lies in a well.
    pub well: u32,
    pub page: u32,
    /// The light that falls on the page from above.
    pub glow: u32,
    /// The bar about this computer, and the same while someone controls it.
    pub bar: u32,
    pub controlled: u32,
    /// Behind the picture of a computer.
    pub picture: u32,
    /// Menus, dialogs and everything else that floats.
    pub floating: u32,
    /// A button that is not the next step.
    pub button: u32,
    pub button_hover: u32,
    pub button_pressed: u32,
    /// Whatever is chosen or under the pointer. Lies on every other surface.
    pub fill: u32,
    pub fill_strong: u32,
    pub fill_pressed: u32,
    pub scrim: u32,
    pub line: u32,
    pub line_strong: u32,
    /// Around the field that takes what is typed.
    pub line_focus: u32,
    pub ink: u32,
    pub ink_soft: u32,
    pub ink_faint: u32,
    /// The next step, and nothing else.
    pub action: u32,
    pub action_hover: u32,
    pub action_pressed: u32,
    pub on_action: u32,
    pub selection: u32,
    pub online: u32,
    pub danger: u32,
    pub danger_hover: u32,
    pub danger_pressed: u32,
    pub on_danger: u32,
    /// Danger as text on a dark surface.
    pub danger_ink: u32,
}

const PALETTE: Palette = Palette {
    well: 0x0f0f11,
    page: 0x151517,
    glow: 0xffffff0a,
    bar: 0x202024,
    controlled: 0x2a1c1e,
    picture: 0x2b2b30,
    floating: 0x212125,
    button: 0x35353b,
    button_hover: 0x404047,
    button_pressed: 0x2a2a2f,
    fill: 0xffffff0f,
    fill_strong: 0xffffff1c,
    fill_pressed: 0xffffff0a,
    scrim: 0x0a0a0c99,
    line: 0xffffff12,
    line_strong: 0xffffff1c,
    line_focus: 0xffffff47,
    ink: 0xebebed,
    ink_soft: 0xababb1,
    ink_faint: 0x8c8c93,
    action: 0xf4c430,
    action_hover: 0xffd44f,
    action_pressed: 0xdcae1f,
    on_action: 0x17171a,
    selection: 0xf4c4304d,
    online: 0x4fbf67,
    danger: 0xc8463d,
    danger_hover: 0xd3544b,
    danger_pressed: 0xb23b33,
    on_danger: 0xffffff,
    danger_ink: 0xee7c70,
};

pub const fn palette() -> &'static Palette {
    &PALETTE
}

/// A color that gets darker towards the bottom, where `low` of its light is left.
pub fn shaded(color: u32, low: f32) -> Background {
    let darker = [16, 8, 0]
        .map(|shift| (((color >> shift) & 0xff) as f32 * low).round() as u32)
        .iter()
        .fold(0, |all, channel| all << 8 | channel);
    linear_gradient(
        180.,
        linear_color_stop(rgb(color), 0.),
        linear_color_stop(rgb(darker), 1.),
    )
}

fn shade(color: u32, y: f32, blur: f32) -> BoxShadow {
    BoxShadow {
        color: rgba(color).into(),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    }
}

/// The upper edge catches the light.
pub fn lit_edge(color: u32) -> BoxShadow {
    BoxShadow {
        inset: true,
        ..shade(color, 1., 0.)
    }
}

/// Lifts menus and dialogs off what lies under them.
pub fn floating_shadow() -> Vec<BoxShadow> {
    vec![
        shade(0x00000066, 14., 40.),
        shade(0x00000040, 2., 6.),
        lit_edge(0xffffff0d),
    ]
}

/// Lifts a button or a picture a little.
pub fn raised(edge: u32) -> Vec<BoxShadow> {
    vec![shade(0x00000059, 1., 2.), lit_edge(edge)]
}

/// Lets a field lie a little deeper than the page.
pub fn sunken() -> Vec<BoxShadow> {
    let inner = BoxShadow {
        inset: true,
        ..shade(0x00000080, 1., 2.)
    };
    vec![inner, shade(0xffffff0a, 1., 0.)]
}

/// Every icon is drawn on a grid of 24 with the same thin line.
const ICONS: &[(&str, &str)] = &[
    (
        "activity",
        r##"<path d="M3 12h4l3-7.5 4.5 15L17.5 12H21"/>"##,
    ),
    ("back", r##"<path d="M15 5.5L8.5 12l6.5 6.5"/>"##),
    (
        "bars",
        r##"<path d="M5 18.5v-4M9.7 18.5V11M14.3 18.5V8M19 18.5v-13"/>"##,
    ),
    ("check", r##"<path d="M5 12.5l4.5 4.5L19 7.5"/>"##),
    ("chevron", r##"<path d="M9 5.5l6.5 6.5L9 18.5"/>"##),
    (
        "clipboard",
        r##"<path d="M8.5 5H6.5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2V7a2 2 0 0 0-2-2h-2"/><rect x="8.5" y="3" width="7" height="4" rx="1"/>"##,
    ),
    (
        "clock",
        r##"<circle cx="12" cy="12" r="8"/><path d="M12 7.5V12l3 2"/>"##,
    ),
    ("close", r##"<path d="M6 6l12 12"/><path d="M18 6L6 18"/>"##),
    (
        "copy",
        r##"<rect x="9" y="9" width="11.5" height="11.5" rx="2"/><path d="M5.5 15H5a1.5 1.5 0 0 1-1.5-1.5V5A1.5 1.5 0 0 1 5 3.5h8.5A1.5 1.5 0 0 1 15 5v.5"/>"##,
    ),
    (
        "disconnect",
        r##"<path d="M12 3.5v8"/><path d="M6.7 6.7a7.5 7.5 0 1 0 10.6 0"/>"##,
    ),
    (
        "dots",
        r##"<g fill="#fff" stroke="none"><circle cx="5.5" cy="12" r="1.6"/><circle cx="12" cy="12" r="1.6"/><circle cx="18.5" cy="12" r="1.6"/></g>"##,
    ),
    (
        "download",
        r##"<path d="M12 4v11.5"/><path d="M7 10.5l5 5 5-5"/><path d="M4.5 20h15"/>"##,
    ),
    (
        "fit",
        r##"<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M6.5 12h11M9 9.5L6.5 12 9 14.5M15 9.5l2.5 2.5-2.5 2.5"/>"##,
    ),
    (
        "folder",
        r##"<path d="M3.5 7a2 2 0 0 1 2-2h4l2.5 2.5h6.5a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z"/>"##,
    ),
    (
        "keyboard",
        r##"<rect x="2.5" y="6" width="19" height="12.5" rx="2"/><path d="M6.5 10h.01M10.2 10h.01M13.8 10h.01M17.5 10h.01M6.5 14.5h.01M17.5 14.5h.01M9.5 14.5h5"/>"##,
    ),
    (
        "maximize",
        r##"<path d="M9 4H5.5A1.5 1.5 0 0 0 4 5.5V9M15 4h3.5A1.5 1.5 0 0 1 20 5.5V9M9 20H5.5A1.5 1.5 0 0 1 4 18.5V15M15 20h3.5a1.5 1.5 0 0 0 1.5-1.5V15"/>"##,
    ),
    (
        "minimize",
        r##"<path d="M9 4v3.5A1.5 1.5 0 0 1 7.5 9H4M15 4v3.5A1.5 1.5 0 0 0 16.5 9H20M9 20v-3.5A1.5 1.5 0 0 0 7.5 15H4M15 20v-3.5a1.5 1.5 0 0 1 1.5-1.5H20"/>"##,
    ),
    (
        "monitor",
        r##"<rect x="3" y="4.5" width="18" height="12" rx="2"/><path d="M12 16.5V20M8 20h8"/>"##,
    ),
    (
        "picture",
        r##"<rect x="3.5" y="5" width="17" height="14" rx="2"/><path d="M7 15l3.2-4 2.6 2.8 1.7-1.8L17 15"/>"##,
    ),
    ("plus", r##"<path d="M12 5v14M5 12h14"/>"##),
    (
        "refresh",
        r##"<path d="M20 12a8 8 0 1 1-2.4-5.7L20 8.5"/><path d="M20 4v4.5h-4.5"/>"##,
    ),
    (
        "search",
        r##"<circle cx="11" cy="11" r="6.5"/><path d="M15.8 15.8L20 20"/>"##,
    ),
    (
        "settings",
        r##"<path d="M4 7.5h9M18.5 7.5H20M4 16.5h1.5M11 16.5h9"/><circle cx="15.75" cy="7.5" r="2.5"/><circle cx="8.25" cy="16.5" r="2.5"/>"##,
    ),
    (
        "upload",
        r##"<path d="M12 15.5V4"/><path d="M7 9l5-5 5 5"/><path d="M4.5 20h15"/>"##,
    ),
];

pub fn icon(name: &'static str, size_px: f32, color: u32) -> Svg {
    debug_assert!(ICONS.iter().any(|(known, _)| *known == name), "{name}");
    svg()
        .path(format!("icon/{name}.svg"))
        .size(Pixels::from(size_px))
        .flex_none()
        .text_color(rgb(color))
}

pub fn svg_asset(path: &str) -> Option<String> {
    let name = path.strip_prefix("icon/")?.strip_suffix(".svg")?;
    let (_, shape) = ICONS.iter().find(|(known, _)| *known == name)?;
    Some(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">{shape}</svg>"##
    ))
}

#[cfg(test)]
mod tests {
    use super::{VEIL, VEIL_INK, VEIL_INK_SOFT, palette, svg_asset};

    fn luminance(color: u32) -> f32 {
        let channel = |shift: u32| {
            let value = ((color >> shift) & 0xff) as f32 / 255.;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(a: u32, b: u32) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_text_is_readable_on_every_surface_it_appears_on() {
        let pal = palette();
        let surfaces = [pal.well, pal.page, pal.bar, pal.controlled, pal.floating];
        for text in [pal.ink, pal.ink_soft, pal.ink_faint, pal.danger_ink] {
            for surface in surfaces {
                let ratio = contrast(text, surface);
                assert!(ratio >= 4.5, "{text:06x} on {surface:06x} has {ratio:.1}");
            }
        }
        for (text, fills) in [
            (pal.ink, [pal.button, pal.button_hover, pal.button_pressed]),
            (
                pal.on_action,
                [pal.action, pal.action_hover, pal.action_pressed],
            ),
            (
                pal.on_danger,
                [pal.danger, pal.danger_pressed, pal.danger_pressed],
            ),
        ] {
            for fill in fills {
                assert!(contrast(text, fill) >= 4.5, "{text:06x} on {fill:06x}");
            }
        }
    }

    #[test]
    fn the_veil_is_translucent_and_its_text_readable_on_a_white_picture() {
        let part = (VEIL & 0xff) as f32 / 255.;
        assert!(part < 0.65, "the picture hardly shines through");
        let under = (0x16 as f32 * part + 255. * (1. - part)).round() as u32;
        let under = under << 16 | under << 8 | under;
        assert!(contrast(VEIL_INK, under) >= 4.5);
        assert!(contrast(VEIL_INK_SOFT, under) >= 3.);
    }

    #[test]
    fn an_icon_is_found_by_its_name_only() {
        assert!(svg_asset("icon/copy.svg").unwrap().ends_with("</svg>"));
        assert_eq!(svg_asset("icon/unknown.svg"), None);
        assert_eq!(svg_asset("copy"), None);
    }
}
