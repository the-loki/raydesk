use gpui::Styled as _;
use gpui::{BoxShadow, Pixels, Svg, point, px, rgb, rgba, svg};

pub const BG_CANVAS: u32 = 0x06080d;
pub const BG_APP: u32 = 0x0b0f17;
pub const BG_SURFACE_1: u32 = 0x111827;
pub const BG_SURFACE_2: u32 = 0x1a2333;
pub const BG_SURFACE_3: u32 = 0x243047;
pub const BG_HUD_SOLID: u32 = 0x101622;
pub const BG_HUD_GLASS: u32 = 0x0d121ce6;
pub const BG_SCRIM: u32 = 0x04070db8;

pub const BORDER_SUBTLE: u32 = 0x222d40;
pub const BORDER_HUD: u32 = 0x2f3d56;
pub const RING_FOCUS: u32 = 0x3b82f6;

pub const TEXT_PRIMARY: u32 = 0xf8fafc;
pub const TEXT_SECONDARY: u32 = 0x94a3b8;
pub const TEXT_MUTED: u32 = 0x64748b;

pub const ACCENT_PRIMARY: u32 = 0x2563eb;
pub const ACCENT_HOVER: u32 = 0x3b82f6;
pub const STATUS_ONLINE: u32 = 0x22c55e;
pub const STATUS_ONLINE_BG: u32 = 0x0f291e;
pub const STATUS_WARNING: u32 = 0xf59e0b;
pub const STATUS_WARNING_BG: u32 = 0x2b1f0e;
pub const STATUS_DANGER: u32 = 0xe11d48;
pub const STATUS_DANGER_HOVER: u32 = 0xf43f5e;
pub const STATUS_DANGER_BG: u32 = 0x3b121d;
pub const STATUS_DANGER_TEXT: u32 = 0xfda4af;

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

pub fn device_status(online: bool, busy: bool) -> (&'static str, u32, u32) {
    if !online {
        ("离线", TEXT_MUTED, BG_SURFACE_2)
    } else if busy {
        ("控制会话占用中", STATUS_WARNING, STATUS_WARNING_BG)
    } else {
        ("在线 · 空闲", STATUS_ONLINE, STATUS_ONLINE_BG)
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
        return "正在建立连接…".into();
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

pub fn hud_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: rgba(0x000000cc).into(),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.),
            inset: false,
        },
        BoxShadow {
            color: rgba(0x000000a6).into(),
            offset: point(px(0.), px(14.)),
            blur_radius: px(32.),
            spread_radius: px(-4.),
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
        "icon/logo.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="2.5" y="4" width="13" height="10" rx="2"/><rect x="8.5" y="10" width="13" height="10" rx="2"/><path d="M12 20v1.5"/><path d="M18 20v1.5"/></svg>"##,
        "icon/monitor.svg" => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><rect x="2.5" y="3.5" width="19" height="13" rx="2"/><path d="M8.5 20.5h7"/><path d="M12 16.5v4"/></svg>"##,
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
        _ => return None,
    };
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::{
        BG_SURFACE_2, STATUS_ONLINE, STATUS_ONLINE_BG, STATUS_WARNING, STATUS_WARNING_BG,
        TEXT_MUTED, device_status, format_bytes, format_mbps, format_telemetry, fuzzy_match,
        svg_asset,
    };

    #[test]
    fn device_status_distinguishes_idle_busy_and_offline_machines() {
        assert_eq!(
            device_status(true, false),
            ("在线 · 空闲", STATUS_ONLINE, STATUS_ONLINE_BG)
        );
        assert_eq!(
            device_status(true, true),
            ("控制会话占用中", STATUS_WARNING, STATUS_WARNING_BG)
        );
        assert_eq!(
            device_status(false, false),
            ("离线", TEXT_MUTED, BG_SURFACE_2)
        );
        assert_eq!(
            device_status(false, true),
            ("离线", TEXT_MUTED, BG_SURFACE_2)
        );
    }

    #[test]
    fn telemetry_and_byte_formatting_render_tabular_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MiB");
        assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.00 GiB");
        assert_eq!(format_mbps(14_800), "14.8 Mbps");
        assert_eq!(format_telemetry(false, false, 0, 0, 0, ""), "正在建立连接…");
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
        ] {
            assert!(svg_asset(name).is_some(), "missing icon {name}");
        }
        assert!(svg_asset("icon/unknown.svg").is_none());
    }
}
