use gpui::Styled as _;
use gpui::{
    Background, BoxShadow, Pixels, Svg, linear_color_stop, linear_gradient, point, px, rgb, rgba,
    svg,
};

pub const LAUNCHER_WIDTH: f32 = 780.0;
pub const LAUNCHER_HEIGHT: f32 = 520.0;
pub const LAUNCHER_MIN_WIDTH: f32 = 640.0;
pub const LAUNCHER_MIN_HEIGHT: f32 = 440.0;
pub const RAIL_WIDTH: f32 = 54.0;

pub const PILL_WIDTH: f32 = 288.0;
pub const PILL_HEIGHT: f32 = 38.0;
pub const PILL_EXPANDED_HEIGHT: f32 = 64.0;

pub const CONSENT_WIDTH: f32 = 324.0;
pub const CONSENT_HEIGHT: f32 = 186.0;

pub const STATUS_DANGER: u32 = 0xc7294a;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub bg_canvas: u32,
    pub bg_rail: u32,
    pub bg_app: u32,
    pub bg_surface_1: u32,
    pub bg_surface_2: u32,
    pub bg_surface_2_hover: u32,
    pub bg_surface_3: u32,
    pub bg_input: u32,
    pub bg_track: u32,
    pub bg_code_well: u32,
    pub bg_hud_glass: u32,
    pub bg_hud_solid: u32,
    pub bg_fab_glass: u32,
    pub bg_scrim: u32,
    pub border_subtle: u32,
    pub border_strong: u32,
    pub accent_border: u32,
    pub ring_focus: u32,
    pub ring_focus_alpha: u32,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub text_on_accent: u32,
    pub accent_grad_top: u32,
    pub accent_primary: u32,
    pub accent_hover_top: u32,
    pub accent_hover: u32,
    pub accent_text: u32,
    pub status_online_fg: u32,
    pub status_online_bg: u32,
    pub status_online_border: u32,
    pub status_warn_fg: u32,
    pub status_warn_bg: u32,
    pub status_warn_border: u32,
    pub status_offline_fg: u32,
    pub status_offline_bg: u32,
    pub status_offline_border: u32,
    pub danger_solid: u32,
    pub danger_solid_top: u32,
    pub danger_solid_hover_top: u32,
    pub danger_solid_hover: u32,
    pub danger_ghost_fg: u32,
    pub danger_ghost_hover_fg: u32,
    pub danger_ghost_bg: u32,
    pub danger_ghost_border: u32,
}

pub const PALETTE: Palette = Palette {
    bg_canvas: 0x1e2433,
    bg_rail: 0x252c3e,
    bg_app: 0x2c3448,
    bg_surface_1: 0x353f57,
    bg_surface_2: 0x3f4b66,
    bg_surface_2_hover: 0x495776,
    bg_surface_3: 0x334873,
    bg_input: 0x242b3d,
    bg_track: 0x232a3b,
    bg_code_well: 0x212838,
    bg_hud_glass: 0x2b344aeb,
    bg_hud_solid: 0x2b344a,
    bg_fab_glass: 0x2b344adb,
    bg_scrim: 0x141a269e,
    border_subtle: 0xffffff17,
    border_strong: 0xffffff29,
    accent_border: 0x6394ff7a,
    ring_focus: 0x6394ff,
    ring_focus_alpha: 0x6394ff47,
    text_primary: 0xf4f7fc,
    text_secondary: 0xcbd6e8,
    text_muted: 0xb2c1d8,
    text_on_accent: 0xffffff,
    accent_grad_top: 0x416ce3,
    accent_primary: 0x3862d6,
    accent_hover_top: 0x3d68dc,
    accent_hover: 0x3158c6,
    accent_text: 0xa6c8ff,
    status_online_fg: 0x5eead4,
    status_online_bg: 0x1d3c3e,
    status_online_border: 0x2e6764,
    status_warn_fg: 0xfcd34d,
    status_warn_bg: 0x423827,
    status_warn_border: 0x785e33,
    status_offline_fg: 0xc2cedf,
    status_offline_bg: 0x384259,
    status_offline_border: 0x52607e,
    danger_solid: STATUS_DANGER,
    danger_solid_top: 0xd93355,
    danger_solid_hover_top: 0xcc2d4e,
    danger_solid_hover: 0xb82242,
    danger_ghost_fg: 0xffa3b4,
    danger_ghost_hover_fg: 0xffc2ce,
    danger_ghost_bg: 0x472a38,
    danger_ghost_border: 0x7d3f57,
};

pub const fn palette() -> &'static Palette {
    &PALETTE
}

pub fn brand_gradient() -> Background {
    linear_gradient(
        180.,
        linear_color_stop(rgb(PALETTE.accent_grad_top), 0.),
        linear_color_stop(rgb(PALETTE.accent_primary), 1.),
    )
}

pub fn brand_hover_gradient() -> Background {
    linear_gradient(
        180.,
        linear_color_stop(rgb(PALETTE.accent_hover_top), 0.),
        linear_color_stop(rgb(PALETTE.accent_hover), 1.),
    )
}

pub fn danger_gradient() -> Background {
    linear_gradient(
        180.,
        linear_color_stop(rgb(PALETTE.danger_solid_top), 0.),
        linear_color_stop(rgb(PALETTE.danger_solid), 1.),
    )
}

pub fn danger_hover_gradient() -> Background {
    linear_gradient(
        180.,
        linear_color_stop(rgb(PALETTE.danger_solid_hover_top), 0.),
        linear_color_stop(rgb(PALETTE.danger_solid_hover), 1.),
    )
}

pub fn card_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: rgba(0xffffff1f).into(),
            offset: point(px(0.), px(1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: true,
        },
        BoxShadow {
            color: rgba(0x0f14226b).into(),
            offset: point(px(0.), px(8.)),
            blur_radius: px(24.),
            spread_radius: px(-10.),
            inset: false,
        },
        BoxShadow {
            color: rgba(0x0f14223d).into(),
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

pub fn hud_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: rgba(0xffffff24).into(),
            offset: point(px(0.), px(1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: true,
        },
        BoxShadow {
            color: rgba(0x0c111e8f).into(),
            offset: point(px(0.), px(18.)),
            blur_radius: px(44.),
            spread_radius: px(-10.),
            inset: false,
        },
        BoxShadow {
            color: rgba(0x0c111e47).into(),
            offset: point(px(0.), px(2.)),
            blur_radius: px(8.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

pub fn accent_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: rgba(0xffffff38).into(),
            offset: point(px(0.), px(1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: true,
        },
        BoxShadow {
            color: rgba(0x18308073).into(),
            offset: point(px(0.), px(3.)),
            blur_radius: px(10.),
            spread_radius: px(-3.),
            inset: false,
        },
    ]
}

pub fn fab_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: rgba(0xffffff38).into(),
            offset: point(px(0.), px(1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: true,
        },
        BoxShadow {
            color: rgba(0x0e142480).into(),
            offset: point(px(0.), px(8.)),
            blur_radius: px(22.),
            spread_radius: px(-4.),
            inset: false,
        },
        BoxShadow {
            color: rgba(0x0e14244d).into(),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.),
            inset: false,
        },
    ]
}

pub fn danger_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: rgba(0xffffff33).into(),
            offset: point(px(0.), px(1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: true,
        },
        BoxShadow {
            color: rgba(0xc7294a66).into(),
            offset: point(px(0.), px(3.)),
            blur_radius: px(10.),
            spread_radius: px(-3.),
            inset: false,
        },
    ]
}

pub fn icon(path: &'static str, size_px: f32, color: u32) -> Svg {
    svg()
        .path(path)
        .size(Pixels::from(size_px))
        .flex_none()
        .text_color(rgb(color))
}

pub fn svg_asset(path: &str) -> Option<&'static [u8]> {
    let bytes: &'static [u8] = match path {
        "icon/monitor.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="12" rx="2.2"/><path d="M8 20h8"/><path d="M12 16v4"/></svg>"##,
        "icon/cast.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M3 16.5A4.5 4.5 0 0 1 7.5 21"/><path d="M3 12.5A8.5 8.5 0 0 1 11.5 21"/><path d="M3 8.5V6a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-4.5"/><circle cx="3.5" cy="20.5" r="0.9" fill="#ffffff"/></svg>"##,
        "icon/org.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="4" width="16" height="16" rx="2.5"/><path d="M9 9h2M13 9h2M9 13h2M13 13h2M10 20v-3.5h4V20"/></svg>"##,
        "icon/search.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="6.5"/><path d="M16 16l4.5 4.5"/></svg>"##,
        "icon/plus.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5v14"/><path d="M5 12h14"/></svg>"##,
        "icon/link.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M13 2L4 14h7l-1 8 9-12h-7l1-8z"/></svg>"##,
        "icon/relay.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="18" r="2.5"/><circle cx="18" cy="6" r="2.5"/><path d="M8.5 18h5a3.5 3.5 0 0 0 0-7h-3a3.5 3.5 0 0 1 0-7h5"/></svg>"##,
        "icon/gauge.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M4.2 18.5a9 9 0 1 1 15.6 0"/><path d="M12 13l4-4"/><circle cx="12" cy="13" r="1.5"/></svg>"##,
        "icon/activity.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12h4l2.4-6.5L14.2 18.5 16.8 12H21"/></svg>"##,
        "icon/keyboard.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><rect x="2.5" y="5.5" width="19" height="13" rx="2"/><path d="M6.5 9.5h.01"/><path d="M10 9.5h.01"/><path d="M14 9.5h.01"/><path d="M17.5 9.5h.01"/><path d="M6.5 13h.01"/><path d="M17.5 13h.01"/><path d="M8.5 15.5h7"/></svg>"##,
        "icon/clipboard.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><rect x="8.5" y="3" width="7" height="3.5" rx="1"/><path d="M8.5 4.8H6a2 2 0 0 0-2 2v12.2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V6.8a2 2 0 0 0-2-2h-2.5"/></svg>"##,
        "icon/copy.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15H4.5A1.5 1.5 0 0 1 3 13.5v-9A1.5 1.5 0 0 1 4.5 3h9A1.5 1.5 0 0 1 15 4.5V5"/></svg>"##,
        "icon/edit.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M15.5 5.5l3 3L8 19H5v-3L15.5 5.5Z"/></svg>"##,
        "icon/trash.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M4.5 7h15M9.5 7V5a1.5 1.5 0 0 1 1.5-1.5h2A1.5 1.5 0 0 1 14.5 5v2M6.5 7l1 12a2 2 0 0 0 2 1.8h5a2 2 0 0 0 2-1.8l1-12"/></svg>"##,
        "icon/more.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#ffffff"><circle cx="6" cy="12" r="1.6"/><circle cx="12" cy="12" r="1.6"/><circle cx="18" cy="12" r="1.6"/></svg>"##,
        "icon/pin.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M12 17v5"/><path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V6a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1Z"/></svg>"##,
        "icon/arrow-left.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M15 6l-6 6 6 6"/></svg>"##,
        "icon/sliders.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h10M18 7h2M4 17h4M12 17h8"/><circle cx="16" cy="7" r="2"/><circle cx="10" cy="17" r="2"/></svg>"##,
        "icon/folder.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 7.5a2 2 0 0 1 2-2h4.2l2 2h6.8a2 2 0 0 1 2 2v7.5a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2v-9.5Z"/></svg>"##,
        "icon/upload.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M12 16V5"/><path d="M7.5 9.5L12 5l4.5 4.5"/><path d="M4.5 18.5h15"/></svg>"##,
        "icon/download.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5v11"/><path d="M7.5 11.5L12 16l4.5-4.5"/><path d="M4.5 18.5h15"/></svg>"##,
        "icon/refresh.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M19.5 12a7.5 7.5 0 1 1-2.2-5.3"/><path d="M19.5 4.5v4.2h-4.2"/></svg>"##,
        "icon/maximize.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M8 4H4v4M16 4h4v4M8 20H4v-4M16 20h4v-4"/></svg>"##,
        "icon/minimize.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M4 14h6v6"/><path d="M20 10h-6V4"/><path d="M14 10l6-6"/><path d="M10 14l-6 6"/></svg>"##,
        "icon/power.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3.5v7.5"/><path d="M6.8 6.4a7.5 7.5 0 1 0 10.4 0"/></svg>"##,
        "icon/shield.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3.5l7 3v5.4c0 4.4-2.9 7.8-7 9.1-4.1-1.3-7-4.7-7-9.1V6.5l7-3Z"/></svg>"##,
        "icon/grip.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 20" fill="#ffffff"><circle cx="3.5" cy="5.5" r="1.2"/><circle cx="8.5" cy="5.5" r="1.2"/><circle cx="3.5" cy="10" r="1.2"/><circle cx="8.5" cy="10" r="1.2"/><circle cx="3.5" cy="14.5" r="1.2"/><circle cx="8.5" cy="14.5" r="1.2"/></svg>"##,
        "icon/close.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M6 6l12 12"/><path d="M18 6L6 18"/></svg>"##,
        "icon/check.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg>"##,
        "icon/key.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><circle cx="8.5" cy="14.5" r="4"/><path d="M11.5 11.5L19.5 3.5"/><path d="M16.5 6.5l2.5 2.5"/><path d="M14 9l2 2"/></svg>"##,
        "icon/users.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M16 20v-1.5a3.5 3.5 0 0 0-3.5-3.5h-5A3.5 3.5 0 0 0 4 18.5V20"/><circle cx="10" cy="8.5" r="3.2"/><path d="M20 20v-1.5a3.2 3.2 0 0 0-2.4-3.1"/><path d="M15.4 5.5a3.1 3.1 0 0 1 0 6"/></svg>"##,
        "icon/chevron-down.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6.5 9.5L12 15l5.5-5.5"/></svg>"##,
        "icon/chevron-right.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9.5 6.5L15 12l-5.5 5.5"/></svg>"##,
        "icon/logout.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M9 20H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h4"/><path d="M15.5 16.5L20 12l-4.5-4.5"/><path d="M20 12H9"/></svg>"##,
        _ => return None,
    };
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::{
        CONSENT_HEIGHT, CONSENT_WIDTH, LAUNCHER_HEIGHT, LAUNCHER_MIN_HEIGHT, LAUNCHER_MIN_WIDTH,
        LAUNCHER_WIDTH, PALETTE, PILL_EXPANDED_HEIGHT, PILL_HEIGHT, PILL_WIDTH, RAIL_WIDTH,
        STATUS_DANGER, palette, svg_asset,
    };

    #[test]
    fn twilight_slate_palette_exposes_single_mid_tone_studio_surface_ladder() {
        let pal = palette();
        assert_eq!(*pal, PALETTE);
        assert_eq!(pal.bg_canvas, 0x1e2433);
        assert_eq!(pal.bg_rail, 0x252c3e);
        assert_eq!(pal.bg_app, 0x2c3448);
        assert_eq!(pal.bg_surface_1, 0x353f57);
        assert_eq!(pal.bg_surface_2, 0x3f4b66);
        assert_eq!(pal.bg_hud_solid, 0x2b344a);
        assert_eq!(pal.bg_hud_glass, 0x2b344aeb);
        assert_eq!(pal.accent_grad_top, 0x416ce3);
        assert_eq!(pal.accent_primary, 0x3862d6);
        assert_eq!(pal.accent_text, 0xa6c8ff);
        assert_eq!(pal.status_online_fg, 0x5eead4);
        assert_eq!(pal.status_warn_fg, 0xfcd34d);
        assert_eq!(pal.danger_solid, STATUS_DANGER);
        assert_eq!(pal.danger_ghost_fg, 0xffa3b4);
    }

    #[test]
    fn studio_window_rail_and_floating_overlay_dimensions_match_layout_contract() {
        assert_eq!((LAUNCHER_WIDTH, LAUNCHER_HEIGHT), (780.0, 520.0));
        assert_eq!((LAUNCHER_MIN_WIDTH, LAUNCHER_MIN_HEIGHT), (640.0, 440.0));
        assert_eq!(RAIL_WIDTH, 54.0);
        assert_eq!(
            (PILL_WIDTH, PILL_HEIGHT, PILL_EXPANDED_HEIGHT),
            (288.0, 38.0, 64.0)
        );
        assert_eq!((CONSENT_WIDTH, CONSENT_HEIGHT), (324.0, 186.0));
    }

    #[test]
    fn embedded_vector_icon_catalog_excludes_removed_theme_dock_and_svg_logo_glyphs() {
        for name in [
            "icon/monitor.svg",
            "icon/cast.svg",
            "icon/org.svg",
            "icon/search.svg",
            "icon/plus.svg",
            "icon/link.svg",
            "icon/relay.svg",
            "icon/gauge.svg",
            "icon/activity.svg",
            "icon/keyboard.svg",
            "icon/clipboard.svg",
            "icon/copy.svg",
            "icon/edit.svg",
            "icon/trash.svg",
            "icon/more.svg",
            "icon/pin.svg",
            "icon/arrow-left.svg",
            "icon/sliders.svg",
            "icon/folder.svg",
            "icon/upload.svg",
            "icon/download.svg",
            "icon/refresh.svg",
            "icon/maximize.svg",
            "icon/minimize.svg",
            "icon/power.svg",
            "icon/shield.svg",
            "icon/grip.svg",
            "icon/close.svg",
            "icon/check.svg",
            "icon/key.svg",
            "icon/users.svg",
            "icon/chevron-down.svg",
            "icon/chevron-right.svg",
            "icon/logout.svg",
        ] {
            assert!(svg_asset(name).is_some(), "missing icon {name}");
        }
        for removed in [
            "icon/logo.svg",
            "icon/dock.svg",
            "icon/sun.svg",
            "icon/moon.svg",
            "icon/unknown.svg",
        ] {
            assert!(svg_asset(removed).is_none(), "unexpected icon {removed}");
        }
    }
}
