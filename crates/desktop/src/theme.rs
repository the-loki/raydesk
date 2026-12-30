use gpui::Styled as _;
use gpui::{
    App, Background, BoxShadow, Global, Pixels, Svg, linear_color_stop, linear_gradient, point, px,
    rgb, rgba, svg,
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

pub const STATUS_DANGER: u32 = 0xe11d48;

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    #[default]
    Dark,
}

impl ThemeMode {
    pub fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim) {
            Some(v) if v.eq_ignore_ascii_case("light") => Self::Light,
            _ => Self::Dark,
        }
    }

    pub fn from_env() -> Self {
        Self::parse(std::env::var("RAYDESK_THEME").ok().as_deref())
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }

    pub fn toggle_icon(self) -> &'static str {
        match self {
            Self::Light => "icon/moon.svg",
            Self::Dark => "icon/sun.svg",
        }
    }
}

pub struct ThemeState(pub ThemeMode);
impl Global for ThemeState {}

pub fn theme_mode(cx: &App) -> ThemeMode {
    cx.try_global::<ThemeState>()
        .map_or_else(ThemeMode::from_env, |s| s.0)
}

pub fn toggle_theme(cx: &mut App) -> ThemeMode {
    let next = theme_mode(cx).toggle();
    cx.set_global(ThemeState(next));
    next
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub mode: ThemeMode,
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
    pub bg_session_glass: u32,
    pub bg_scrim: u32,
    pub border_subtle: u32,
    pub border_strong: u32,
    pub specular_top: u32,
    pub accent_border: u32,
    pub ring_focus: u32,
    pub ring_focus_alpha: u32,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub text_muted_aa: u32,
    pub text_on_accent: u32,
    pub accent_primary: u32,
    pub accent_hover: u32,
    pub accent_grad_top: u32,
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
    pub danger_solid_hover: u32,
    pub danger_ghost_fg: u32,
    pub danger_ghost_bg: u32,
    pub danger_ghost_hover: u32,
    pub danger_ghost_border: u32,
}

impl Palette {
    pub const fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                mode,
                bg_canvas: 0x06080d,
                bg_rail: 0x090b11,
                bg_app: 0x0d1018,
                bg_surface_1: 0x131824,
                bg_surface_2: 0x1a2030,
                bg_surface_2_hover: 0x222a3e,
                bg_surface_3: 0x1b2440,
                bg_input: 0x0e121b,
                bg_track: 0x0b0e15,
                bg_code_well: 0x090c13,
                bg_hud_glass: 0x10141fe6,
                bg_hud_solid: 0x111622,
                bg_session_glass: 0x0e121ce6,
                bg_scrim: 0x04060bb8,
                border_subtle: 0xffffff12,
                border_strong: 0xffffff21,
                specular_top: 0xffffff17,
                accent_border: 0x6382ff70,
                ring_focus: 0x5b7bff,
                ring_focus_alpha: 0x4361ee47,
                text_primary: 0xf1f5fb,
                text_secondary: 0x9eaac0,
                text_muted: 0x7d89a1,
                text_muted_aa: 0x94a3b8,
                text_on_accent: 0xffffff,
                accent_primary: 0x4361ee,
                accent_hover: 0x5672ff,
                accent_grad_top: 0x5975ff,
                accent_text: 0x8fa8ff,
                status_online_fg: 0x34d399,
                status_online_bg: 0x0b2620,
                status_online_border: 0x165242,
                status_warn_fg: 0xfbbf24,
                status_warn_bg: 0x291d0b,
                status_warn_border: 0x5c3e14,
                status_offline_fg: 0x94a3b8,
                status_offline_bg: 0x181e2b,
                status_offline_border: 0x273044,
                danger_solid: STATUS_DANGER,
                danger_solid_hover: 0xf43f5e,
                danger_ghost_fg: 0xfda4af,
                danger_ghost_bg: 0x2e111c,
                danger_ghost_hover: 0x421728,
                danger_ghost_border: 0x612036,
            },
            ThemeMode::Light => Self {
                mode,
                bg_canvas: 0x06080d,
                bg_rail: 0xe8ecf4,
                bg_app: 0xf2f4f8,
                bg_surface_1: 0xffffff,
                bg_surface_2: 0xeef1f7,
                bg_surface_2_hover: 0xe2e7f0,
                bg_surface_3: 0xe5ecff,
                bg_input: 0xffffff,
                bg_track: 0xe5eaf3,
                bg_code_well: 0xf1f5fb,
                bg_hud_glass: 0xf8fafceb,
                bg_hud_solid: 0xf8fafc,
                bg_session_glass: 0x0e121ce6,
                bg_scrim: 0x0f172a52,
                border_subtle: 0x0f172a14,
                border_strong: 0x0f172a26,
                specular_top: 0xffffffcc,
                accent_border: 0x3b56e04d,
                ring_focus: 0x3b56e0,
                ring_focus_alpha: 0x3b56e033,
                text_primary: 0x111625,
                text_secondary: 0x4b556b,
                text_muted: 0x647088,
                text_muted_aa: 0x4b556b,
                text_on_accent: 0xffffff,
                accent_primary: 0x3b56e0,
                accent_hover: 0x2f48cc,
                accent_grad_top: 0x4d6bff,
                accent_text: 0x3451d1,
                status_online_fg: 0x047857,
                status_online_bg: 0xecfdf5,
                status_online_border: 0xa7f3d0,
                status_warn_fg: 0xb45309,
                status_warn_bg: 0xfffbeb,
                status_warn_border: 0xfde68a,
                status_offline_fg: 0x475569,
                status_offline_bg: 0xf1f5f9,
                status_offline_border: 0xcbd5e1,
                danger_solid: STATUS_DANGER,
                danger_solid_hover: 0xbe123c,
                danger_ghost_fg: 0xbe123c,
                danger_ghost_bg: 0xfff1f2,
                danger_ghost_hover: 0xffe4e6,
                danger_ghost_border: 0xfecdd3,
            },
        }
    }
}

pub fn palette(cx: &App) -> Palette {
    Palette::for_mode(theme_mode(cx))
}

pub const fn session_palette() -> Palette {
    Palette::for_mode(ThemeMode::Dark)
}

pub fn brand_gradient(pal: &Palette) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(rgb(pal.accent_grad_top), 0.),
        linear_color_stop(rgb(pal.accent_primary), 1.),
    )
}

pub fn brand_hover_gradient(pal: &Palette) -> Background {
    let top = match pal.mode {
        ThemeMode::Dark => 0x6883ff,
        ThemeMode::Light => 0x425fe6,
    };
    linear_gradient(
        180.,
        linear_color_stop(rgb(top), 0.),
        linear_color_stop(rgb(pal.accent_hover), 1.),
    )
}

pub fn danger_gradient() -> Background {
    linear_gradient(
        180.,
        linear_color_stop(rgb(0xf43f5e), 0.),
        linear_color_stop(rgb(STATUS_DANGER), 1.),
    )
}

pub fn danger_hover_gradient() -> Background {
    linear_gradient(
        180.,
        linear_color_stop(rgb(0xfb7185), 0.),
        linear_color_stop(rgb(0xf43f5e), 1.),
    )
}

pub fn card_shadow_for(mode: ThemeMode) -> Vec<BoxShadow> {
    match mode {
        ThemeMode::Dark => vec![
            BoxShadow {
                color: rgba(0xffffff17).into(),
                offset: point(px(0.), px(1.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
            BoxShadow {
                color: rgba(0x0000009e).into(),
                offset: point(px(0.), px(10.)),
                blur_radius: px(26.),
                spread_radius: px(-10.),
                inset: false,
            },
        ],
        ThemeMode::Light => vec![
            BoxShadow {
                color: rgba(0xfffffff2).into(),
                offset: point(px(0.), px(1.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
            BoxShadow {
                color: rgba(0x0f172a1c).into(),
                offset: point(px(0.), px(8.)),
                blur_radius: px(22.),
                spread_radius: px(-10.),
                inset: false,
            },
        ],
    }
}

pub fn hud_shadow_for(mode: ThemeMode) -> Vec<BoxShadow> {
    match mode {
        ThemeMode::Dark => vec![
            BoxShadow {
                color: rgba(0xffffff1c).into(),
                offset: point(px(0.), px(1.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
            BoxShadow {
                color: rgba(0x000000c7).into(),
                offset: point(px(0.), px(20.)),
                blur_radius: px(48.),
                spread_radius: px(-10.),
                inset: false,
            },
        ],
        ThemeMode::Light => vec![
            BoxShadow {
                color: rgba(0x0f172a14).into(),
                offset: point(px(0.), px(2.)),
                blur_radius: px(6.),
                spread_radius: px(0.),
                inset: false,
            },
            BoxShadow {
                color: rgba(0x0f172a2e).into(),
                offset: point(px(0.), px(18.)),
                blur_radius: px(40.),
                spread_radius: px(-12.),
                inset: false,
            },
        ],
    }
}

pub fn accent_shadow_for(mode: ThemeMode) -> Vec<BoxShadow> {
    let glow = match mode {
        ThemeMode::Dark => 0x4361ee33,
        ThemeMode::Light => 0x3b56e029,
    };
    vec![
        BoxShadow {
            color: rgba(0xffffff33).into(),
            offset: point(px(0.), px(1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: true,
        },
        BoxShadow {
            color: rgba(0x0408169e).into(),
            offset: point(px(0.), px(2.)),
            blur_radius: px(6.),
            spread_radius: px(-2.),
            inset: false,
        },
        BoxShadow {
            color: rgba(glow).into(),
            offset: point(px(0.), px(1.)),
            blur_radius: px(5.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

pub fn danger_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: rgba(0xffffff2e).into(),
            offset: point(px(0.), px(1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: true,
        },
        BoxShadow {
            color: rgba(0xe11d484d).into(),
            offset: point(px(0.), px(2.)),
            blur_radius: px(8.),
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
        "icon/logo.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-linecap="round" stroke-linejoin="round"><rect x="2.5" y="3.5" width="19" height="17" rx="4.2" stroke-width="1.85"/><path d="M8.5 8.5L13.6 12L8.5 15.5" stroke-width="2.1"/><path d="M14.2 8.5L17.4 12L14.2 15.5" stroke-width="1.85" stroke-opacity="0.72"/></svg>"##,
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
        "icon/dock.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="4" width="16" height="16" rx="2.5"/><rect x="7" y="7" width="4" height="4" rx="1" fill="#ffffff" stroke="none"/></svg>"##,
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
        "icon/sun.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="4"/><path d="M12 3v2M12 19v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M3 12h2M19 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/></svg>"##,
        "icon/moon.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M19.5 14.2A7.5 7.5 0 0 1 9.8 4.5a7.5 7.5 0 1 0 9.7 9.7Z"/></svg>"##,
        "icon/chevron-down.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6.5 9.5L12 15l5.5-5.5"/></svg>"##,
        "icon/logout.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M9 20H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h4"/><path d="M15.5 16.5L20 12l-4.5-4.5"/><path d="M20 12H9"/></svg>"##,
        _ => return None,
    };
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::{
        CONSENT_HEIGHT, CONSENT_WIDTH, LAUNCHER_HEIGHT, LAUNCHER_MIN_HEIGHT, LAUNCHER_MIN_WIDTH,
        LAUNCHER_WIDTH, PILL_EXPANDED_HEIGHT, PILL_HEIGHT, PILL_WIDTH, Palette, RAIL_WIDTH,
        STATUS_DANGER, ThemeMode, session_palette, svg_asset,
    };

    #[test]
    fn theme_defaults_to_obsidian_dark_and_toggles_to_cloud_slate_light() {
        assert_eq!(ThemeMode::default(), ThemeMode::Dark);
        assert_eq!(ThemeMode::parse(None), ThemeMode::Dark);
        assert_eq!(ThemeMode::parse(Some("")), ThemeMode::Dark);
        assert_eq!(ThemeMode::parse(Some("dark")), ThemeMode::Dark);
        assert_eq!(ThemeMode::parse(Some("light")), ThemeMode::Light);
        assert_eq!(ThemeMode::parse(Some(" LIGHT ")), ThemeMode::Light);
        assert_eq!(ThemeMode::Dark.toggle(), ThemeMode::Light);
        assert_eq!(ThemeMode::Light.toggle(), ThemeMode::Dark);

        let dark = Palette::for_mode(ThemeMode::Dark);
        let light = Palette::for_mode(ThemeMode::Light);
        assert_eq!(dark.bg_canvas, 0x06080d);
        assert_eq!(dark.bg_rail, 0x090b11);
        assert_eq!(dark.bg_app, 0x0d1018);
        assert_eq!(dark.bg_surface_1, 0x131824);
        assert_eq!(dark.bg_surface_2, 0x1a2030);
        assert_eq!(dark.accent_primary, 0x4361ee);
        assert_eq!(light.bg_app, 0xf2f4f8);
        assert_eq!(light.bg_rail, 0xe8ecf4);
        assert_eq!(light.bg_surface_1, 0xffffff);
        assert_eq!(light.accent_primary, 0x3b56e0);
        assert_eq!(dark.danger_solid, STATUS_DANGER);
        assert_eq!(light.danger_solid, STATUS_DANGER);
        assert_eq!(session_palette().mode, ThemeMode::Dark);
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
    fn embedded_vector_icon_catalog_resolves_every_studio_icon() {
        for name in [
            "icon/logo.svg",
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
            "icon/dock.svg",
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
            "icon/sun.svg",
            "icon/moon.svg",
            "icon/chevron-down.svg",
            "icon/logout.svg",
        ] {
            assert!(svg_asset(name).is_some(), "missing icon {name}");
        }
        assert!(svg_asset("icon/unknown.svg").is_none());
    }
}
