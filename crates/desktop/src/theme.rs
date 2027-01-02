//! Colors, measures, letters and icons of every window.

use gpui::Styled as _;
use gpui::{BoxShadow, Font, FontFallbacks, Pixels, Svg, font, point, px, rgb, rgba, svg};
use std::{borrow::Cow, sync::LazyLock};

pub const LAUNCHER_WIDTH: f32 = 640.0;
pub const LAUNCHER_HEIGHT: f32 = 432.0;
pub const LAUNCHER_MIN_WIDTH: f32 = 560.0;
pub const LAUNCHER_MIN_HEIGHT: f32 = 430.0;
/// The side of the main window, and the gap around the sheet beside it.
pub const SIDE_WIDTH: f32 = 186.0;
pub const SHEET_GAP: f32 = 8.0;
/// Above the sheet, where the window has its own buttons.
pub const TITLE_HEIGHT: f32 = 26.0;
/// Space between the edges of the sheet and what it shows.
pub const PAGE_MARGIN: f32 = 20.0;

/// The corners of everything but the small lights and the logo.
pub const CORNER: f32 = 4.0;

/// How many pixels wide the last picture of a computer is kept.
pub const PICTURE_WIDTH: u32 = 480;

pub const PILL_WIDTH: f32 = 248.0;
pub const PILL_HEIGHT: f32 = 34.0;
pub const PILL_EXPANDED_HEIGHT: f32 = 66.0;

/// Under text that lies on a picture, which shines through. The text on it is brighter than
/// elsewhere, because the picture may be white.
pub const VEIL: u32 = 0x141416bd;
pub const VEIL_INK: u32 = 0xf6f6f8;
pub const VEIL_INK_SOFT: u32 = 0xcdcdd2;
/// Under the performance bar, and how dense it is while the pointer is over it, and otherwise.
pub const BAR: u32 = 0x2a2c30;
pub const BAR_UNDER_POINTER: f32 = 0.9;
pub const BAR_AT_REST: f32 = 0.72;
/// Delays on that bar: not felt, felt, disturbing.
pub const PACES: [u32; 3] = [0x7fe0a8, 0xf7c66f, 0xffa79c];
/// The color of the logo, where something has to stand out on a picture.
pub const BRAND: u32 = 0xf4c430;

/// Has the letters that the font of the program lacks.
const FONT_CHINESE: &str = if cfg!(windows) {
    "Microsoft YaHei UI"
} else {
    "Noto Sans CJK SC"
};

pub const FONT_MONO: &str = if cfg!(windows) {
    "Consolas"
} else {
    "DejaVu Sans Mono"
};

/// The letters of the program. Its digits are all of the same width.
pub fn ui_font() -> Font {
    static FONT: LazyLock<Font> = LazyLock::new(|| Font {
        fallbacks: Some(FontFallbacks::from_fonts(vec![FONT_CHINESE.into()])),
        ..font("Aileron")
    });
    FONT.clone()
}

pub fn font_files() -> Vec<Cow<'static, [u8]>> {
    vec![
        include_bytes!("../../../web/aileron-regular.otf").into(),
        include_bytes!("../../../web/aileron-medium.otf").into(),
    ]
}

/// Solid colors are `0xRRGGBB`. Lines, veils and shades are `0xRRGGBBAA`.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// The window around the sheet.
    pub window: u32,
    /// The sheet with the computers or the settings.
    pub page: u32,
    /// What is typed or chosen from.
    pub well: u32,
    /// Stands where the picture of a computer will be.
    pub blank: u32,
    /// Behind the first letter of the account.
    pub avatar: u32,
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
    /// Under everything that is raised.
    pub shadow: u32,
    pub ink: u32,
    pub ink_soft: u32,
    pub ink_faint: u32,
    /// The next step, and whatever is switched on.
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
    /// Danger as text.
    pub danger_ink: u32,
}

const PALETTE: Palette = Palette {
    window: 0xececee,
    page: 0xffffff,
    well: 0xf3f3f4,
    blank: 0xededef,
    avatar: 0xd3d5da,
    floating: 0xffffff,
    button: 0xffffff,
    button_hover: 0xf6f6f7,
    button_pressed: 0xececee,
    fill: 0x1415180d,
    fill_strong: 0x14151818,
    fill_pressed: 0x14151814,
    scrim: 0x14151838,
    line: 0x14151812,
    line_strong: 0x14151821,
    line_focus: 0x14151873,
    shadow: 0x14151814,
    ink: 0x141518,
    ink_soft: 0x4f5258,
    ink_faint: 0x676a71,
    action: 0x141518,
    action_hover: 0x2f3136,
    action_pressed: 0x000000,
    on_action: 0xffffff,
    selection: 0xf4c43080,
    online: 0x2f9e62,
    danger: 0xc8463d,
    danger_hover: 0xd3544b,
    danger_pressed: 0xb23b33,
    on_danger: 0xffffff,
    danger_ink: 0xb8382e,
};

pub const fn palette() -> &'static Palette {
    &PALETTE
}

fn shade(color: u32, y: f32, blur: f32, spread: f32) -> BoxShadow {
    BoxShadow {
        color: rgba(color).into(),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    }
}

/// Lifts menus and dialogs off what lies under them.
pub fn floating_shadow() -> Vec<BoxShadow> {
    vec![
        shade(0x0000002e, 12., 36., 0.),
        shade(0x00000014, 2., 6., 0.),
    ]
}

fn lifted(line: u32) -> Vec<BoxShadow> {
    vec![shade(line, 0., 0., 1.), shade(palette().shadow, 1., 2., 0.)]
}

/// Lifts a button a little, with a hairline around it.
pub fn raised() -> Vec<BoxShadow> {
    lifted(palette().line_strong)
}

/// The same for the sheet, which is large enough to stand out with less.
pub fn sheet_edge() -> Vec<BoxShadow> {
    lifted(palette().line)
}

/// Every icon is drawn on a grid of 24 with the same thin line.
const ICONS: &[(&str, &str)] = &[
    (
        "account",
        r##"<circle cx="12" cy="8" r="3.8"/><path d="M4.8 20c.8-3.7 3.6-5.8 7.2-5.8s6.4 2.1 7.2 5.8"/>"##,
    ),
    (
        "activity",
        r##"<path d="M3 12h4l3-7.5 4.5 15L17.5 12H21"/>"##,
    ),
    (
        "arrow",
        r##"<path d="M4.5 12h15M13 5.5l6.5 6.5-6.5 6.5"/>"##,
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
    ("minus", r##"<path d="M6 12h12"/>"##),
    (
        "monitor",
        r##"<rect x="3" y="4.5" width="18" height="12" rx="2"/><path d="M12 16.5V20M8 20h8"/>"##,
    ),
    (
        "mouse",
        r##"<rect x="6.5" y="3.5" width="11" height="17" rx="5.5"/><path d="M12 7.5v3"/>"##,
    ),
    (
        "picture",
        r##"<rect x="3.5" y="5" width="17" height="14" rx="2"/><path d="M7 15l3.2-4 2.6 2.8 1.7-1.8L17 15"/>"##,
    ),
    (
        "refresh",
        r##"<path d="M20 12a8 8 0 1 1-2.4-5.7L20 8.5"/><path d="M20 4v4.5h-4.5"/>"##,
    ),
    (
        "search",
        r##"<circle cx="11" cy="11" r="6.5"/><path d="M15.8 15.8L20 20"/>"##,
    ),
    (
        "server",
        r##"<rect x="4" y="4.5" width="16" height="6.5" rx="2"/><rect x="4" y="13" width="16" height="6.5" rx="2"/><path d="M7.5 7.8h.01M7.5 16.3h.01"/>"##,
    ),
    (
        "settings",
        r##"<path d="M4 7.5h9M18.5 7.5H20M4 16.5h1.5M11 16.5h9"/><circle cx="15.75" cy="7.5" r="2.5"/><circle cx="8.25" cy="16.5" r="2.5"/>"##,
    ),
    (
        "share",
        r##"<path d="M5 13.5V18a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-4.5M12 15V4M8 8l4-4 4 4"/>"##,
    ),
    (
        "sound",
        r##"<path d="M4.5 9.5v5h3.2L12 18V6L7.7 9.5z"/><path d="M15.2 9.3a4 4 0 0 1 0 5.4M17.8 6.8a7.5 7.5 0 0 1 0 10.4"/>"##,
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
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">{shape}</svg>"##
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        BAR, BAR_AT_REST, BAR_UNDER_POINTER, PACES, VEIL, VEIL_INK, VEIL_INK_SOFT, palette,
        svg_asset,
    };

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
        let surfaces = [pal.window, pal.page, pal.well, pal.floating];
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
        assert!(part < 0.8, "the picture hardly shines through");
        let under = (0x16 as f32 * part + 255. * (1. - part)).round() as u32;
        let under = under << 16 | under << 8 | under;
        assert!(contrast(VEIL_INK, under) >= 4.5);
        assert!(contrast(VEIL_INK_SOFT, under) >= 3.);
    }

    #[test]
    fn the_texts_of_the_performance_bar_are_readable_over_a_white_picture() {
        for (part, least) in [(BAR_UNDER_POINTER, 4.5), (BAR_AT_REST, 3.)] {
            let under = [16, 8, 0].map(|shift| {
                let gray = ((BAR >> shift) & 0xff) as f32;
                ((gray * part + 255. * (1. - part)) as u32) << shift
            });
            let under = under[0] | under[1] | under[2];
            for color in PACES.into_iter().chain([VEIL_INK]) {
                let ratio = contrast(color, under);
                assert!(ratio >= least, "{color:06x} on {under:06x} has {ratio:.2}");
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
