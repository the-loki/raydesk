//! Colors, measures and icons of every window.

use gpui::Styled as _;
use gpui::{BoxShadow, Pixels, Svg, point, px, rgb, rgba, svg};

pub const LAUNCHER_WIDTH: f32 = 800.0;
pub const LAUNCHER_HEIGHT: f32 = 520.0;
pub const LAUNCHER_MIN_WIDTH: f32 = 680.0;
pub const LAUNCHER_MIN_HEIGHT: f32 = 440.0;
pub const RAIL_WIDTH: f32 = 72.0;
/// Space between the edges of a page and its content.
pub const PAGE_MARGIN: f32 = 24.0;
/// Pages of a wide window stay as wide as this, so that rows stay easy to follow.
pub const PAGE_MAX_WIDTH: f32 = 1040.0;

/// How many pixels wide the last picture of a computer is kept.
pub const PICTURE_WIDTH: u32 = 480;

pub const PILL_WIDTH: f32 = 280.0;
pub const PILL_HEIGHT: f32 = 40.0;
pub const PILL_EXPANDED_HEIGHT: f32 = 74.0;

/// Under text that lies on a picture, which shines through.
pub const VEIL: u32 = 0x141416b8;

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
    /// The rail, fields and the wells that hold numbers.
    pub well: u32,
    pub page: u32,
    pub card: u32,
    pub card_hover: u32,
    /// Behind the picture of a computer.
    pub picture: u32,
    /// Buttons, and whatever is chosen or under the pointer. Lies on every other surface.
    pub fill: u32,
    pub fill_strong: u32,
    pub fill_pressed: u32,
    /// Menus, dialogs and everything else that floats.
    pub floating: u32,
    /// The card of this computer while someone controls it.
    pub controlled: u32,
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
    well: 0x17171a,
    page: 0x1b1b1e,
    card: 0x222226,
    card_hover: 0x27272b,
    picture: 0x1e1e21,
    fill: 0xffffff12,
    fill_strong: 0xffffff1f,
    fill_pressed: 0xffffff0a,
    floating: 0x252529,
    controlled: 0x2e2326,
    scrim: 0x0000008c,
    line: 0xffffff0f,
    line_strong: 0xffffff1f,
    line_focus: 0xffffff57,
    ink: 0xececec,
    ink_soft: 0xb0b0b4,
    ink_faint: 0x929298,
    action: 0xf4c430,
    action_hover: 0xffd44f,
    action_pressed: 0xdcae1f,
    on_action: 0x17171a,
    selection: 0xf4c4304d,
    online: 0x58c26b,
    danger: 0xc8463d,
    danger_hover: 0xd3544b,
    danger_pressed: 0xb23b33,
    on_danger: 0xffffff,
    danger_ink: 0xee7c70,
};

pub const fn palette() -> &'static Palette {
    &PALETTE
}

/// Lifts menus and dialogs off what lies under them.
pub fn floating_shadow() -> Vec<BoxShadow> {
    let shade = |color, y, blur| BoxShadow {
        color: rgba(color).into(),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    };
    vec![shade(0x00000066, 14., 40.), shade(0x00000040, 2., 6.)]
}

/// Every icon is drawn on a grid of 24 with the same thin line.
const ICONS: &[(&str, &str)] = &[
    (
        "activity",
        r##"<path d="M3 12h4l3-7.5 4.5 15L17.5 12H21"/>"##,
    ),
    ("check", r##"<path d="M5 12.5l4.5 4.5L19 7.5"/>"##),
    ("chevron", r##"<path d="M9 5.5l6.5 6.5L9 18.5"/>"##),
    (
        "clipboard-get",
        r##"<path d="M8.5 5H6.5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2V7a2 2 0 0 0-2-2h-2"/><rect x="8.5" y="3" width="7" height="4" rx="1"/><path d="M12 10.5v6.5"/><path d="M9.25 14.25L12 17l2.75-2.75"/>"##,
    ),
    (
        "clipboard-send",
        r##"<path d="M8.5 5H6.5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2V7a2 2 0 0 0-2-2h-2"/><rect x="8.5" y="3" width="7" height="4" rx="1"/><path d="M12 17v-6.5"/><path d="M9.25 13.25L12 10.5l2.75 2.75"/>"##,
    ),
    ("close", r##"<path d="M6 6l12 12"/><path d="M18 6L6 18"/>"##),
    // Stands alone and large, which needs a thinner line.
    (
        "computer",
        r##"<g stroke-width=".8"><rect x="3" y="4.5" width="18" height="12" rx="1.5"/><path d="M12 16.5V20M8.5 20h7"/></g>"##,
    ),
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
        "refresh",
        r##"<path d="M20 12a8 8 0 1 1-2.4-5.7L20 8.5"/><path d="M20 4v4.5h-4.5"/>"##,
    ),
    (
        "secure",
        r##"<rect x="5" y="10.5" width="14" height="9.5" rx="2"/><path d="M8.5 10.5V8a3.5 3.5 0 0 1 7 0v2.5"/>"##,
    ),
    (
        "settings",
        r##"<path d="M4 7.5h9M18.5 7.5H20M4 16.5h1.5M11 16.5h9"/><circle cx="15.75" cy="7.5" r="2.5"/><circle cx="8.25" cy="16.5" r="2.5"/>"##,
    ),
    (
        "sliders",
        r##"<path d="M4 8h8M18 8h2M4 16h2M12 16h8"/><circle cx="15" cy="8" r="2.5"/><circle cx="9" cy="16" r="2.5"/>"##,
    ),
    (
        "upload",
        r##"<path d="M12 15.5V4"/><path d="M7 9l5-5 5 5"/><path d="M4.5 20h15"/>"##,
    ),
    (
        "user",
        r##"<circle cx="12" cy="8" r="3.75"/><path d="M4.75 20c.5-3.75 3.5-5.75 7.25-5.75s6.75 2 7.25 5.75"/>"##,
    ),
    (
        "users",
        r##"<circle cx="9" cy="8.5" r="3.25"/><path d="M2.75 19.5c.5-3.25 3-5 6.25-5s5.75 1.75 6.25 5"/><path d="M15.5 5.5a3.25 3.25 0 0 1 0 6"/><path d="M17.5 14.8c2 .6 3.4 2.2 3.75 4.7"/>"##,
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
    use super::{palette, svg_asset};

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
        let surfaces = [
            pal.well,
            pal.page,
            pal.card,
            pal.card_hover,
            pal.floating,
            pal.controlled,
        ];
        for text in [pal.ink, pal.ink_soft, pal.ink_faint, pal.danger_ink] {
            for surface in surfaces {
                let ratio = contrast(text, surface);
                assert!(ratio >= 4.5, "{text:06x} on {surface:06x} has {ratio:.1}");
            }
        }
        for (text, fills) in [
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
    fn an_icon_is_found_by_its_name_only() {
        assert!(svg_asset("icon/copy.svg").unwrap().ends_with("</svg>"));
        assert_eq!(svg_asset("icon/unknown.svg"), None);
        assert_eq!(svg_asset("copy"), None);
    }
}
