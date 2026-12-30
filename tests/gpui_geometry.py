"""Where things are in Raydesk's own windows, in window or screen coordinates."""

LAUNCHER_SIZE = (780, 520)
RAIL_WIDTH = 54
FAB_SIZE = 36
FAB_DEFAULT_ORIGIN = 12
EDGE_MARGIN = 8
OVERLAY_GAP = 8
MENU_WIDTH = 188
MENU_HEIGHT = 250
POPOVER_SIZES = {
    "keys": (216, 106),
    "clipboard": (232, 82),
    "files": (256, 180),
}
SHARING_PILL_SIZE = (288, 38)
CONSENT_CARD_SIZE = (324, 186)
FLOATING_RIGHT_MARGIN = 12
SHARING_PILL_TOP_MARGIN = 12
CONSENT_RIGHT_MARGIN = 16
CONSENT_BOTTOM_MARGIN = 16

DEFAULT_SCREEN_CANVAS_PROBE = (352, 320)
FULLSCREEN_TOP_PROBE = (576, 22)

_SESSION_MENU_ROW_OFFSETS = {
    "perf": (94, 61),
    "keys": (94, 93),
    "clipboard": (94, 125),
    "files": (94, 157),
    "fullscreen": (94, 189),
    "disconnect": (94, 228),
}

_SESSION_POPOVER_OFFSETS = {
    "key-cad": ("keys", 58, 49),
    "key-win": ("keys", 161, 49),
    "key-alttab": ("keys", 58, 82),
    "key-prtsc": ("keys", 161, 82),
    "push": ("clipboard", 61, 53),
    "pull": ("clipboard", 171, 53),
    "upload": ("files", 206, 22),
}


def clamp_fab_pos(x, y, width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    max_x = max(EDGE_MARGIN, width - FAB_SIZE - EDGE_MARGIN)
    max_y = max(EDGE_MARGIN, height - FAB_SIZE - EDGE_MARGIN)
    return (
        round(min(max(x, EDGE_MARGIN), max_x)),
        round(min(max(y, EDGE_MARGIN), max_y)),
    )


def compute_overlay_layout(
    raw_fab=(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
    viewport=LAUNCHER_SIZE,
    popover="files",
):
    vw, vh = viewport
    clamp = lambda v, lo, hi: min(max(v, lo), max(lo, hi))
    fab = clamp_fab_pos(raw_fab[0], raw_fab[1], vw, vh)
    pop_w, pop_h = POPOVER_SIZES.get(popover, POPOVER_SIZES["keys"])

    menu_raw_x = (
        fab[0] if fab[0] + MENU_WIDTH + EDGE_MARGIN <= vw else fab[0] + FAB_SIZE - MENU_WIDTH
    )
    menu_x = round(clamp(menu_raw_x, EDGE_MARGIN, vw - MENU_WIDTH - EDGE_MARGIN))

    menu_raw_y = (
        fab[1] + FAB_SIZE + OVERLAY_GAP
        if fab[1] + FAB_SIZE + OVERLAY_GAP + MENU_HEIGHT + EDGE_MARGIN <= vh
        else fab[1] - OVERLAY_GAP - MENU_HEIGHT
    )
    menu_y = round(clamp(menu_raw_y, EDGE_MARGIN, vh - MENU_HEIGHT - EDGE_MARGIN))

    pop_raw_y = menu_y
    if menu_x + MENU_WIDTH + OVERLAY_GAP + pop_w + EDGE_MARGIN <= vw:
        pop_raw_x = menu_x + MENU_WIDTH + OVERLAY_GAP
    elif menu_x - OVERLAY_GAP - pop_w >= EDGE_MARGIN:
        pop_raw_x = menu_x - OVERLAY_GAP - pop_w
    else:
        pop_raw_x = clamp(fab[0], EDGE_MARGIN, vw - pop_w - EDGE_MARGIN)
        pop_raw_y = (
            fab[1] + FAB_SIZE + OVERLAY_GAP
            if fab[1] + FAB_SIZE + OVERLAY_GAP + pop_h + EDGE_MARGIN <= vh
            else fab[1] - OVERLAY_GAP - pop_h
        )
    pop_x = round(clamp(pop_raw_x, EDGE_MARGIN, vw - pop_w - EDGE_MARGIN))
    pop_y = round(clamp(pop_raw_y, EDGE_MARGIN, vh - pop_h - EDGE_MARGIN))

    return {"fab": fab, "menu": (menu_x, menu_y), "popover": (pop_x, pop_y)}


def session_fab_point(
    pos=(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
    width=LAUNCHER_SIZE[0],
    height=LAUNCHER_SIZE[1],
):
    ox, oy = clamp_fab_pos(pos[0], pos[1], width, height)
    half = FAB_SIZE // 2
    return (ox + half, oy + half)


def session_menu_point(
    control,
    fab_pos=(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
    width=LAUNCHER_SIZE[0],
    height=LAUNCHER_SIZE[1],
):
    if control not in _SESSION_MENU_ROW_OFFSETS:
        raise ValueError(f"unknown session menu control: {control}")
    mx, my = compute_overlay_layout(fab_pos, (width, height))["menu"]
    dx, dy = _SESSION_MENU_ROW_OFFSETS[control]
    return (mx + dx, my + dy)


def session_popover_point(
    control,
    fab_pos=(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
    width=LAUNCHER_SIZE[0],
    height=LAUNCHER_SIZE[1],
):
    if control not in _SESSION_POPOVER_OFFSETS:
        raise ValueError(f"unknown session popover control: {control}")
    kind, dx, dy = _SESSION_POPOVER_OFFSETS[control]
    px, py = compute_overlay_layout(fab_pos, (width, height), popover=kind)["popover"]
    return (px + dx, py + dy)


def inbox_download_point(
    row=0,
    fab_pos=(FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN),
    width=LAUNCHER_SIZE[0],
    height=LAUNCHER_SIZE[1],
):
    px, py = compute_overlay_layout(fab_pos, (width, height), popover="files")["popover"]
    return (px + 225, py + 60 + row * 29)


def centered_origin(
    screen_width,
    screen_height,
    window_width=LAUNCHER_SIZE[0],
    window_height=LAUNCHER_SIZE[1],
):
    return ((screen_width - window_width) // 2, (screen_height - window_height) // 2)


def auth_host_sharing_point(width=LAUNCHER_SIZE[0]):
    return (width - 62, 29)


def rail_tab_point(tab, height=LAUNCHER_SIZE[1]):
    cx = RAIL_WIDTH // 2
    top_tabs = {
        "devices": 72,
        "org": 116,
        "sharing": 160,
        "palette": 204,
    }
    if tab in top_tabs:
        return (cx, top_tabs[tab])
    bottom_offsets = {
        "password": 97,
        "logout": 27,
    }
    if tab in bottom_offsets:
        return (cx, height - bottom_offsets[tab])
    raise ValueError(f"unknown rail tab: {tab}")


def add_device_point(width=LAUNCHER_SIZE[0]):
    return (width - 62, 24)


def org_header_action_point(action, width=LAUNCHER_SIZE[0], owner=True):
    offsets = (
        {"invite": 60, "join": 148, "create": 230}
        if owner
        else {"join": 54, "create": 136}
    )
    if action not in offsets:
        raise ValueError(f"unknown org header action: {action}")
    return (width - offsets[action], 24)


def org_invite_point(width=LAUNCHER_SIZE[0]):
    return org_header_action_point("invite", width=width, owner=True)


def device_action_point(action, row=0, width=LAUNCHER_SIZE[0]):
    cols = 3 if width >= 1020 else 2
    deck_inner = width - RAIL_WIDTH - 32
    card_w = (deck_inner - (cols - 1) * 12) / cols
    r, c = divmod(row, cols)
    card_left = RAIL_WIDTH + 16 + c * (card_w + 12)
    card_right = card_left + card_w
    card_top = 62 + r * 171
    footer_y = round(card_top + 134)
    offsets = {
        "connect": (round(card_right - 42), footer_y),
        "forget": (round(card_right - 89), footer_y),
        "rename": (round(card_right - 120), footer_y),
        "stage": (round(card_left + card_w * 0.5), round(card_top + 54)),
    }
    if action not in offsets:
        raise ValueError(f"unknown device action: {action}")
    return offsets[action]


def member_remove_point(row=1, width=LAUNCHER_SIZE[0]):
    return (width - 55, 186 + row * 45)


def modal_confirm_point(width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    return (width // 2 + 130, height // 2 + 34)


def sharing_fps_point(fps, width=LAUNCHER_SIZE[0], has_rail=False):
    dx = {30: 41, 60: 167, 120: 293} if has_rail else {30: 18, 60: 144, 120: 270}
    if fps not in dx:
        raise ValueError(f"unknown sharing fps preset: {fps}")
    return (width // 2 + dx[fps], 162)


def sharing_unattended_point(width=LAUNCHER_SIZE[0], has_rail=False):
    return (width // 2 + (167 if has_rail else 144), 262)


def sharing_start_point(width=LAUNCHER_SIZE[0], has_rail=False):
    return (width // 2 + (167 if has_rail else 144), 444)


def sharing_unlink_point(width=LAUNCHER_SIZE[0]):
    return (width // 2 - 213, 450)


def sharing_confirm_unlink_point(width=LAUNCHER_SIZE[0]):
    return (width // 2 - 245, 449)


def floating_window_origin(screen_width, kind="pill", screen_height=800):
    if kind == "pill":
        return (
            screen_width - FLOATING_RIGHT_MARGIN - SHARING_PILL_SIZE[0],
            SHARING_PILL_TOP_MARGIN,
        )
    if kind == "consent":
        return (
            screen_width - CONSENT_RIGHT_MARGIN - CONSENT_CARD_SIZE[0],
            screen_height - CONSENT_BOTTOM_MARGIN - CONSENT_CARD_SIZE[1],
        )
    raise ValueError(f"unknown floating window kind: {kind}")


def consent_button_point(allow=True, screen_width=None, screen_height=800):
    lx, ly = (238, 156) if allow else (86, 156)
    if screen_width is None:
        return (lx, ly)
    ox, oy = floating_window_origin(screen_width, "consent", screen_height=screen_height)
    return (ox + lx, oy + ly)


def sharing_pill_button_point(action="stop", screen_width=None):
    points = {"stop": (255, 19), "main": (207, 19)}
    if action not in points:
        raise ValueError(f"unknown sharing pill action: {action}")
    lx, ly = points[action]
    if screen_width is None:
        return (lx, ly)
    ox, oy = floating_window_origin(screen_width, "pill")
    return (ox + lx, oy + ly)


def consent_surface_probe_point(screen_width=None, screen_height=800):
    lx, ly = (16, 100)
    if screen_width is None:
        return (lx, ly)
    ox, oy = floating_window_origin(screen_width, "consent", screen_height=screen_height)
    return (ox + lx, oy + ly)


def auth_surface_probe_point():
    return (60, 260)


def hub_surface_probe_point(width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    return (width // 2 + 10, height - 30)


def modal_scrim_probe_point(width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    return (width - 24, height - 24)


def window_canvas_probe_point(width=800, height=600):
    return canvas_point(width, height, 0.4125, 0.4567)


def session_release_point(height=664):
    return (3, height // 2)


def direct_surface_bounds(width, height, source_size=(800, 600)):
    src_w, src_h = source_size
    ratio = min(width / max(1, src_w), height / max(1, src_h))
    view_w = int(src_w * ratio + 0.5)
    view_h = int(src_h * ratio + 0.5)
    left = int((width - view_w) * 0.5 + 0.5)
    top = int((height - view_h) * 0.5 + 0.5)
    return (left, top, view_w, view_h)


def canvas_point(width, height, rx=0.5, ry=0.5, source_size=None):
    """A point in the picture, which is letterboxed when its source size is given."""
    if source_size is None:
        return (round(width * rx), round(height * ry))
    src_w, src_h = source_size
    scale = min(width / src_w, height / src_h)
    view_w = src_w * scale
    view_h = src_h * scale
    left = (width - view_w) / 2.0
    top = (height - view_h) / 2.0
    return (round(left + view_w * rx), round(top + view_h * ry))
