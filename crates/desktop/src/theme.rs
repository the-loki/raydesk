use gpui::Styled as _;
use gpui::{App, BoxShadow, Global, Pixels, Svg, point, px, rgb, rgba, svg};

pub const LAUNCHER_WIDTH: f32 = 780.0;
pub const LAUNCHER_HEIGHT: f32 = 520.0;
pub const LAUNCHER_MIN_WIDTH: f32 = 640.0;
pub const LAUNCHER_MIN_HEIGHT: f32 = 440.0;
pub const RAIL_WIDTH: f32 = 52.0;

pub const PILL_WIDTH: f32 = 276.0;
pub const PILL_HEIGHT: f32 = 36.0;
pub const PILL_EXPANDED_HEIGHT: f32 = 58.0;

pub const CONSENT_WIDTH: f32 = 308.0;
pub const CONSENT_HEIGHT: f32 = 172.0;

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
    #[default]
    Light,
    Dark,
}

impl ThemeMode {
    pub fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim) {
            Some(v) if v.eq_ignore_ascii_case("dark") => Self::Dark,
            _ => Self::Light,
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
    pub bg_app: u32,
    pub bg_rail: u32,
    pub bg_surface_1: u32,
    pub bg_surface_2: u32,
    pub bg_surface_2_hover: u32,
    pub bg_surface_3: u32,
    pub bg_hud_glass: u32,
    pub bg_hud_solid: u32,
    pub bg_scrim: u32,
    pub bg_canvas: u32,
    pub border_subtle: u32,
    pub border_strong: u32,
    pub ring_focus: u32,
    pub ring_focus_alpha: u32,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub text_on_accent: u32,
    pub accent_primary: u32,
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
    pub danger_solid_hover: u32,
    pub danger_ghost_fg: u32,
    pub danger_ghost_bg: u32,
    pub danger_ghost_hover: u32,
    pub danger_ghost_border: u32,
}

impl Palette {
    pub const fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self {
                mode,
                bg_app: 0xf5f6f8,
                bg_rail: 0xeceef2,
                bg_surface_1: 0xffffff,
                bg_surface_2: 0xf1f3f6,
                bg_surface_2_hover: 0xe6e9ef,
                bg_surface_3: 0xe8f0fe,
                bg_hud_glass: 0xfffffff0,
                bg_hud_solid: 0xffffff,
                bg_scrim: 0x0f172a3d,
                bg_canvas: 0x0d0f14,
                border_subtle: 0xe3e6ec,
                border_strong: 0xcbd2df,
                ring_focus: 0x2563eb,
                ring_focus_alpha: 0x2563eb26,
                text_primary: 0x18181b,
                text_secondary: 0x52525b,
                text_muted: 0x71717a,
                text_on_accent: 0xffffff,
                accent_primary: 0x2563eb,
                accent_hover: 0x1d4ed8,
                accent_text: 0x1d4ed8,
                status_online_fg: 0x15803d,
                status_online_bg: 0xecfdf5,
                status_online_border: 0xbbf7d0,
                status_warn_fg: 0xb45309,
                status_warn_bg: 0xfffbeb,
                status_warn_border: 0xfde68a,
                status_offline_fg: 0x52525b,
                status_offline_bg: 0xf4f4f5,
                status_offline_border: 0xe4e4e7,
                danger_solid: STATUS_DANGER,
                danger_solid_hover: 0xbe123c,
                danger_ghost_fg: 0xbe123c,
                danger_ghost_bg: 0xfff1f2,
                danger_ghost_hover: 0xffe4e6,
                danger_ghost_border: 0xfecdd3,
            },
            ThemeMode::Dark => Self {
                mode,
                bg_app: 0x121316,
                bg_rail: 0x0d0e11,
                bg_surface_1: 0x181a1f,
                bg_surface_2: 0x20232a,
                bg_surface_2_hover: 0x272b33,
                bg_surface_3: 0x1e293b,
                bg_hud_glass: 0x16181ef0,
                bg_hud_solid: 0x16181e,
                bg_scrim: 0x050608a8,
                bg_canvas: 0x0d0f14,
                border_subtle: 0x262932,
                border_strong: 0x343844,
                ring_focus: 0x3b82f6,
                ring_focus_alpha: 0x3b82f636,
                text_primary: 0xf4f4f5,
                text_secondary: 0xa1a1aa,
                text_muted: 0x71717a,
                text_on_accent: 0xffffff,
                accent_primary: 0x2563eb,
                accent_hover: 0x3b82f6,
                accent_text: 0x60a5fa,
                status_online_fg: 0x22c55e,
                status_online_bg: 0x0f291e,
                status_online_border: 0x164e35,
                status_warn_fg: 0xf59e0b,
                status_warn_bg: 0x2b1f0e,
                status_warn_border: 0x573b12,
                status_offline_fg: 0xa1a1aa,
                status_offline_bg: 0x20232a,
                status_offline_border: 0x2c303a,
                danger_solid: STATUS_DANGER,
                danger_solid_hover: 0xf43f5e,
                danger_ghost_fg: 0xfda4af,
                danger_ghost_bg: 0x33131d,
                danger_ghost_hover: 0x471826,
                danger_ghost_border: 0x5c1f30,
            },
        }
    }
}

pub fn palette(cx: &App) -> Palette {
    Palette::for_mode(theme_mode(cx))
}

pub fn device_status_for(pal: &Palette, online: bool, busy: bool) -> (&'static str, u32, u32, u32) {
    if !online {
        (
            "离线",
            pal.status_offline_fg,
            pal.status_offline_bg,
            pal.status_offline_border,
        )
    } else if busy {
        (
            "占用中",
            pal.status_warn_fg,
            pal.status_warn_bg,
            pal.status_warn_border,
        )
    } else {
        (
            "在线 · 空闲",
            pal.status_online_fg,
            pal.status_online_bg,
            pal.status_online_border,
        )
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MIB {
        format!("{:.1} KiB", b / KIB)
    } else if b < GIB {
        format!("{:.1} MiB", b / MIB)
    } else {
        format!("{:.2} GiB", b / GIB)
    }
}

pub fn format_mbps(bitrate_kbps: u32) -> String {
    format!("{:.1} Mbps", f64::from(bitrate_kbps) / 1000.0)
}

pub fn format_telemetry(
    ready: bool,
    relay: bool,
    width: u32,
    height: u32,
    fps: u32,
    decoder: &str,
) -> String {
    if !ready {
        return "连接中…".into();
    }
    let route = if relay { "中继" } else { "直连" };
    let mut out = if width > 0 && height > 0 {
        format!("{route} · {width}×{height} · {fps} FPS")
    } else {
        format!("{route} · {fps} FPS")
    };
    if !decoder.is_empty() {
        out.push_str(" · ");
        out.push_str(decoder);
    }
    out
}

pub fn fuzzy_match(query: &str, candidate: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return true;
    }
    let mut chars = candidate.chars().flat_map(char::to_lowercase);
    for target in q.chars().flat_map(char::to_lowercase) {
        if !chars.any(|c| c == target) {
            return false;
        }
    }
    true
}

pub fn hud_shadow_for(mode: ThemeMode) -> Vec<BoxShadow> {
    match mode {
        ThemeMode::Light => vec![
            BoxShadow {
                color: rgba(0x0f172a0f).into(),
                offset: point(px(0.), px(1.)),
                blur_radius: px(2.),
                spread_radius: px(0.),
                inset: false,
            },
            BoxShadow {
                color: rgba(0x0f172a1c).into(),
                offset: point(px(0.), px(8.)),
                blur_radius: px(22.),
                spread_radius: px(-3.),
                inset: false,
            },
        ],
        ThemeMode::Dark => vec![
            BoxShadow {
                color: rgba(0x000000b8).into(),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(1.),
                inset: false,
            },
            BoxShadow {
                color: rgba(0x0000008c).into(),
                offset: point(px(0.), px(10.)),
                blur_radius: px(26.),
                spread_radius: px(-4.),
                inset: false,
            },
        ],
    }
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
        "icon/logo.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="2.5" y="4" width="13" height="10" rx="2"/><rect x="8.5" y="10" width="13" height="10" rx="2"/><path d="M12 20v1.5"/><path d="M18 20v1.5"/></svg>"##,
        "icon/monitor.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><rect x="2.5" y="3.5" width="19" height="13" rx="2"/><path d="M8.5 20.5h7"/><path d="M12 16.5v4"/></svg>"##,
        "icon/cast.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M2 16.1A5 5 0 0 1 5.9 20"/><path d="M2 12.05A9 9 0 0 1 9.95 20"/><path d="M2 8V6a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-6"/><circle cx="2" cy="20" r="1"/></svg>"##,
        "icon/org.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3L3 7.5 12 12l9-4.5L12 3z"/><path d="M3 12.5l9 4.5 9-4.5"/><path d="M3 17l9 4.5 9-4.5"/></svg>"##,
        "icon/search.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="7"/><path d="M20 20l-4.2-4.2"/></svg>"##,
        "icon/plus.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5v14"/><path d="M5 12h14"/></svg>"##,
        "icon/link.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M13 2L4 14h7l-1 8 9-12h-7l1-8z"/></svg>"##,
        "icon/relay.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="18" r="2.5"/><circle cx="18" cy="6" r="2.5"/><path d="M8.5 18h5a3.5 3.5 0 0 0 0-7h-3a3.5 3.5 0 0 1 0-7h5"/></svg>"##,
        "icon/gauge.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M4.2 18.5a9 9 0 1 1 15.6 0"/><path d="M12 13l4-4"/><circle cx="12" cy="13" r="1.5"/></svg>"##,
        "icon/keyboard.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><rect x="2.5" y="5.5" width="19" height="13" rx="2"/><path d="M6.5 9.5h.01"/><path d="M10 9.5h.01"/><path d="M14 9.5h.01"/><path d="M17.5 9.5h.01"/><path d="M6.5 13h.01"/><path d="M17.5 13h.01"/><path d="M8.5 15.5h7"/></svg>"##,
        "icon/clipboard.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><rect x="8.5" y="3" width="7" height="3.5" rx="1"/><path d="M8.5 4.8H6a2 2 0 0 0-2 2v12.2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V6.8a2 2 0 0 0-2-2h-2.5"/></svg>"##,
        "icon/folder.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6.5a2 2 0 0 1 2-2h4.2l2 2.2H19a2 2 0 0 1 2 2v9.3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6.5z"/></svg>"##,
        "icon/upload.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 15V4"/><path d="M7.5 8.5L12 4l4.5 4.5"/><path d="M4 17.5v1.5a1.5 1.5 0 0 0 1.5 1.5h13a1.5 1.5 0 0 0 1.5-1.5v-1.5"/></svg>"##,
        "icon/download.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 4v11"/><path d="M7.5 10.5L12 15l4.5-4.5"/><path d="M4 17.5v1.5a1.5 1.5 0 0 0 1.5 1.5h13a1.5 1.5 0 0 0 1.5-1.5v-1.5"/></svg>"##,
        "icon/refresh.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M20 11a8 8 0 1 0 2 5.3"/><path d="M20 4v7h-7"/></svg>"##,
        "icon/maximize.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M15 4h5v5"/><path d="M9 20H4v-5"/><path d="M20 4l-6 6"/><path d="M4 20l6-6"/></svg>"##,
        "icon/minimize.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M4 14h6v6"/><path d="M20 10h-6V4"/><path d="M14 10l6-6"/><path d="M10 14l-6 6"/></svg>"##,
        "icon/power.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3v9"/><path d="M17.6 6.6a8 8 0 1 1-11.2 0"/></svg>"##,
        "icon/shield.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3l7.5 3.2v5.4c0 4.8-3.2 8.4-7.5 9.9-4.3-1.5-7.5-5.1-7.5-9.9V6.2L12 3z"/><path d="M9 12l2 2 4-4"/></svg>"##,
        "icon/grip.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#ffffff"><circle cx="9" cy="6" r="1.4"/><circle cx="15" cy="6" r="1.4"/><circle cx="9" cy="12" r="1.4"/><circle cx="15" cy="12" r="1.4"/><circle cx="9" cy="18" r="1.4"/><circle cx="15" cy="18" r="1.4"/></svg>"##,
        "icon/close.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><path d="M18 6L6 18"/><path d="M6 6l12 12"/></svg>"##,
        "icon/check.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 6L9 17l-5-5"/></svg>"##,
        "icon/key.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="15" r="4"/><path d="M10.9 12.1L20 3"/><path d="M17 6l2.5 2.5"/><path d="M14.5 8.5L17 11"/></svg>"##,
        "icon/users.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><circle cx="9" cy="8" r="3.5"/><path d="M3 19.5c0-3.1 2.7-5.5 6-5.5s6 2.4 6 5.5"/><circle cx="17" cy="9" r="2.5"/><path d="M17 14.5c2.3 0 4 1.7 4 4.2"/></svg>"##,
        "icon/sun.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="4"/><path d="M12 2.5v2"/><path d="M12 19.5v2"/><path d="M4.93 4.93l1.41 1.41"/><path d="M17.66 17.66l1.41 1.41"/><path d="M2.5 12h2"/><path d="M19.5 12h2"/><path d="M4.93 19.07l1.41-1.41"/><path d="M17.66 6.34l1.41-1.41"/></svg>"##,
        "icon/moon.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M20.5 14.8A8.5 8.5 0 0 1 9.2 3.5a8.5 8.5 0 1 0 11.3 11.3z"/></svg>"##,
        "icon/chevron-down.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9l6 6 6-6"/></svg>"##,
        "icon/logout.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"/><path d="M16 17l5-5-5-5"/><path d="M21 12H9"/></svg>"##,
        _ => return None,
    };
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::{
        CONSENT_HEIGHT, CONSENT_WIDTH, LAUNCHER_HEIGHT, LAUNCHER_MIN_HEIGHT, LAUNCHER_MIN_WIDTH,
        LAUNCHER_WIDTH, PILL_EXPANDED_HEIGHT, PILL_HEIGHT, PILL_WIDTH, Palette, RAIL_WIDTH,
        STATUS_DANGER, ThemeMode, device_status_for, format_bytes, format_mbps, format_telemetry,
        fuzzy_match, svg_asset,
    };

    #[test]
    fn theme_defaults_to_porcelain_light_and_toggles_cleanly() {
        assert_eq!(ThemeMode::default(), ThemeMode::Light);
        assert_eq!(ThemeMode::parse(None), ThemeMode::Light);
        assert_eq!(ThemeMode::parse(Some("")), ThemeMode::Light);
        assert_eq!(ThemeMode::parse(Some("light")), ThemeMode::Light);
        assert_eq!(ThemeMode::parse(Some("dark")), ThemeMode::Dark);
        assert_eq!(ThemeMode::parse(Some(" DARK ")), ThemeMode::Dark);
        assert_eq!(ThemeMode::Light.toggle(), ThemeMode::Dark);
        assert_eq!(ThemeMode::Dark.toggle(), ThemeMode::Light);

        let light = Palette::for_mode(ThemeMode::Light);
        let dark = Palette::for_mode(ThemeMode::Dark);
        assert_eq!(light.bg_app, 0xf5f6f8);
        assert_eq!(light.bg_rail, 0xeceef2);
        assert_eq!(light.bg_surface_1, 0xffffff);
        assert_eq!(dark.bg_app, 0x121316);
        assert_eq!(dark.bg_rail, 0x0d0e11);
        assert_eq!(dark.bg_surface_1, 0x181a1f);
        assert_eq!(light.danger_solid, STATUS_DANGER);
        assert_eq!(dark.danger_solid, STATUS_DANGER);
    }

    #[test]
    fn compact_window_and_rail_dimensions_preserve_petite_proportions() {
        assert_eq!((LAUNCHER_WIDTH, LAUNCHER_HEIGHT), (780.0, 520.0));
        assert_eq!((LAUNCHER_MIN_WIDTH, LAUNCHER_MIN_HEIGHT), (640.0, 440.0));
        assert_eq!(RAIL_WIDTH, 52.0);
        assert_eq!(
            (PILL_WIDTH, PILL_HEIGHT, PILL_EXPANDED_HEIGHT),
            (276.0, 36.0, 58.0)
        );
        assert_eq!((CONSENT_WIDTH, CONSENT_HEIGHT), (308.0, 172.0));
    }

    #[test]
    fn device_status_distinguishes_idle_busy_and_offline_machines_in_both_themes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let pal = Palette::for_mode(mode);
            assert_eq!(
                device_status_for(&pal, true, false),
                (
                    "在线 · 空闲",
                    pal.status_online_fg,
                    pal.status_online_bg,
                    pal.status_online_border
                )
            );
            assert_eq!(
                device_status_for(&pal, true, true),
                (
                    "占用中",
                    pal.status_warn_fg,
                    pal.status_warn_bg,
                    pal.status_warn_border
                )
            );
            assert_eq!(
                device_status_for(&pal, false, false),
                (
                    "离线",
                    pal.status_offline_fg,
                    pal.status_offline_bg,
                    pal.status_offline_border
                )
            );
        }
    }

    #[test]
    fn telemetry_and_byte_formatting_render_tabular_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MiB");
        assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.00 GiB");
        assert_eq!(format_mbps(14_800), "14.8 Mbps");
        assert_eq!(format_telemetry(false, false, 0, 0, 0, ""), "连接中…");
        assert_eq!(
            format_telemetry(true, false, 1920, 1080, 120, "NVDEC"),
            "直连 · 1920×1080 · 120 FPS · NVDEC"
        );
        assert_eq!(
            format_telemetry(true, true, 1280, 720, 60, ""),
            "中继 · 1280×720 · 60 FPS"
        );
    }

    #[test]
    fn fuzzy_match_supports_case_insensitive_subsequence_queries() {
        assert!(fuzzy_match("", "Studio Linux"));
        assert!(fuzzy_match("stlnx", "Studio Linux"));
        assert!(fuzzy_match("渲染", "4K 渲染工作站"));
        assert!(!fuzzy_match("mac", "Studio Linux"));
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
            "icon/keyboard.svg",
            "icon/clipboard.svg",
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
