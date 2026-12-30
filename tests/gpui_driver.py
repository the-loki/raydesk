"""Authoritative GPUI window geometry, surface probes, and semantic actions."""
from contextlib import closing, contextmanager, nullcontext
from io import BytesIO
from pathlib import Path
import os
import subprocess as sp
import time

from harness import ART, BIN, DEFAULT_PASSWORD, process

LAUNCHER_SIZE = (780, 520)
RAIL_WIDTH = 54
SESSION_BAR_HEIGHT = 0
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
SHARING_PILL_FILE_SIZE = (288, 64)
CONSENT_CARD_SIZE = (324, 186)
FLOATING_RIGHT_MARGIN = 12
SHARING_PILL_TOP_MARGIN = 12
CONSENT_RIGHT_MARGIN = 16
CONSENT_BOTTOM_MARGIN = 16

MAIN_WINDOW_PATTERN = "^Raydesk$"
SHARING_PILL_TITLE = "Raydesk 共享"
CONSENT_CARD_TITLE = "Raydesk 授权"

DEFAULT_SCREEN_CANVAS_PROBE = (352, 320)
FULLSCREEN_TOP_PROBE = (576, 22)
MENU_OVERLAY_PROBE = (160, 245)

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


def sharing_back_point(width=LAUNCHER_SIZE[0]):
    return (width - 58, 26)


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


def window_canvas_probe_point(width=800, height=600, fullscreen=False):
    return canvas_point(width, height, 0.4125, 0.4567, fullscreen=fullscreen)


def window_size_for_canvas(canvas_width, canvas_height, fullscreen=False):
    del fullscreen
    return (canvas_width, canvas_height + SESSION_BAR_HEIGHT)


def session_release_point(height=664):
    return (3, height // 2)


def direct_surface_bounds(width, height, source_size=(800, 600), fullscreen=False):
    del fullscreen
    top = SESSION_BAR_HEIGHT
    canvas_w = width
    canvas_h = height - top
    src_w, src_h = source_size
    ratio = min(canvas_w / max(1, src_w), canvas_h / max(1, src_h))
    view_w = int(src_w * ratio + 0.5)
    view_h = int(src_h * ratio + 0.5)
    left = int((canvas_w - view_w) * 0.5 + 0.5)
    vtop = top + int((canvas_h - view_h) * 0.5 + 0.5)
    return (left, vtop, view_w, view_h)


def canvas_point(
    width,
    height,
    rx=0.5,
    ry=0.5,
    fullscreen=False,
    source_size=None,
):
    del fullscreen
    top = SESSION_BAR_HEIGHT
    canvas_w = width
    canvas_h = height - top
    if source_size is None:
        return (round(canvas_w * rx), top + round(canvas_h * ry))
    src_w, src_h = source_size
    scale = min(canvas_w / src_w, canvas_h / src_h)
    view_w = src_w * scale
    view_h = src_h * scale
    left = (canvas_w - view_w) / 2.0
    vtop = top + (canvas_h - view_h) / 2.0
    return (round(left + view_w * rx), round(vtop + view_h * ry))


def is_twilight_slate(rgb):
    r, g, b = rgb
    return 30 <= r <= 68 and 36 <= g <= 78 and 52 <= b <= 104 and b > g > r


def is_hub_background(rgb):
    return is_twilight_slate(rgb)


def is_modal_scrim_clear(rgb):
    r, g, b = rgb
    return 38 <= r <= 54 and 46 <= g <= 62 and 64 <= b <= 84


def is_primary_accent(rgb):
    return 45 <= rgb[0] <= 100 and 82 <= rgb[1] <= 145 and rgb[2] >= 195


def bgrx_has_primary_accent(bgrx, min_hits=40):
    hits = 0
    for i in range(0, len(bgrx), 4):
        if is_primary_accent((bgrx[i + 2], bgrx[i + 1], bgrx[i])):
            hits += 1
            if hits >= min_hits:
                return True
    return False


def is_brand_blue(rgb):
    return rgb[0] <= 125 and 78 <= rgb[1] <= 185 and rgb[2] >= 195


def is_dominant_channel(rgb, index, high=150, low=115):
    return (
        rgb[index] > high
        and rgb[(index + 1) % 3] < low
        and rgb[(index + 2) % 3] < low
    )


def xdo(*args, display=None):
    env = os.environ if display is None else {**os.environ, "DISPLAY": display}
    return sp.check_output(
        ["xdotool", *map(str, args)],
        text=True,
        env=env,
        stderr=sp.DEVNULL,
    ).strip()


def find_aux_window(title, expected_size=None, display=None):
    from Xlib import X
    from Xlib.display import Display

    d = Display(display)
    try:
        atom = d.intern_atom("_NET_WM_NAME")
        utf8 = d.intern_atom("UTF8_STRING")
        for win in d.screen().root.query_tree().children:
            try:
                if win.get_attributes().map_state != X.IsViewable:
                    continue
                prop = win.get_full_property(atom, utf8)
                name = prop.value.decode("utf-8", "ignore") if prop else ""
                if name == title:
                    geom = win.get_geometry()
                    if expected_size and (geom.width, geom.height) != expected_size:
                        continue
                    return str(win.id)
            except Exception:
                continue
        return None
    finally:
        d.close()


def _poll_until(condition, timeout=10, interval=0.05):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = condition()
        if value:
            return value
        time.sleep(interval)
    raise TimeoutError(f"condition timed out in {timeout}s")


class GpuiDriver:
    """Semantic driver hiding GPUI X11 and nested Wayland coordinate calculations."""

    def __init__(
        self,
        display=None,
        wid=None,
        origin=None,
        size=LAUNCHER_SIZE,
        wayland_env=None,
        use_grim=False,
        xdo_runner=None,
    ):
        self.display = display
        self.wid = str(wid) if wid is not None else None
        self.origin = origin
        self.size = tuple(size)
        self.wayland_env = wayland_env
        self.use_grim = use_grim or (wayland_env is not None)
        self._xdo_runner = xdo_runner
        self.fab_pos = (FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN)
        self._popover_open = False

    def xdo(self, *args):
        if self._xdo_runner is not None:
            return self._xdo_runner(*args)
        return xdo(*args, display=self.display)

    def wait_main_window(
        self,
        proc=None,
        timeout=20,
        compositor_min_width=None,
        compositor_exact_width=None,
        focus=True,
    ):
        def visible():
            if proc is not None:
                assert proc.poll() is None
            if compositor_min_width is not None or compositor_exact_width is not None:
                from Xlib.display import Display

                target_display = self.display or os.environ.get("DISPLAY")
                with closing(Display(target_display)) as d:
                    for win in d.screen().root.query_tree().children:
                        w = win.get_geometry().width
                        if compositor_exact_width is not None and w == compositor_exact_width:
                            return str(win.id)
                        if compositor_min_width is not None and w >= compositor_min_width:
                            return str(win.id)
                return None
            try:
                lines = self.xdo("search", "--onlyvisible", "--name", MAIN_WINDOW_PATTERN).splitlines()
                return lines[0] if lines else None
            except sp.CalledProcessError:
                return None

        found = _poll_until(visible, timeout)
        if focus:
            self.xdo("windowfocus", "--sync", found)
        if self.origin is None and compositor_min_width is None and compositor_exact_width is None:
            self.wid = found
            self._sync_window_size()
        return found

    def window_geometry(self, wid=None):
        target = wid or self.wid
        assert target is not None, "no X11 window id bound"
        raw = self.xdo("getwindowgeometry", "--shell", target)
        return {
            k: int(v) if v.lstrip("-").isdigit() else v
            for line in raw.splitlines()
            if "=" in line
            for k, v in [line.split("=", 1)]
        }

    def _sync_window_size(self):
        if self.wid is None:
            return
        geom = self.window_geometry()
        if "WIDTH" in geom and "HEIGHT" in geom:
            self.size = (int(geom["WIDTH"]), int(geom["HEIGHT"]))

    def resize_window(self, width, height, move_to=None, sync=True):
        assert self.wid is not None, "resize_window requires X11 wid"
        cmd = []
        if move_to is not None:
            cmd.extend(["windowmove", self.wid, move_to[0], move_to[1]])
        cmd.append("windowsize")
        if sync:
            cmd.append("--sync")
        cmd.extend([self.wid, width, height])
        self.xdo(*cmd)
        self.size = (width, height)

    def resize_for_canvas(self, canvas_width, canvas_height, move_to=None, sync=True):
        w, h = window_size_for_canvas(canvas_width, canvas_height)
        self.resize_window(w, h, move_to=move_to, sync=sync)
        return (w, h)

    def click_point(self, x, y, pause=0.0, wid=None, sync=False):
        target = wid or (self.wid if self.origin is None else None)
        cmd = ["mousemove"]
        if sync:
            cmd.append("--sync")
        if target is not None:
            cmd.extend(["--window", target, x, y, "click", 1])
        elif self.origin is not None:
            ox, oy = self.origin
            cmd.extend([ox + x, oy + y, "click", 1])
        else:
            cmd.extend([x, y, "click", 1])
        self.xdo(*cmd)
        if pause > 0:
            time.sleep(pause)

    def click_screen(self, x, y, pause=0.0):
        self.xdo("mousemove", x, y, "click", 1)
        if pause > 0:
            time.sleep(pause)

    def move_point(self, x, y, wid=None):
        target = wid or (self.wid if self.origin is None else None)
        if target is not None:
            self.xdo("mousemove", "--window", target, x, y)
        elif self.origin is not None:
            ox, oy = self.origin
            self.xdo("mousemove", ox + x, oy + y)
        else:
            self.xdo("mousemove", x, y)

    def login_keyboard(self, user="alice", password="test-passphrase-long", settle=1.0):
        self.xdo("type", user)
        self.xdo("key", "Tab")
        self.xdo("type", password)
        self.xdo("key", "Return")
        if settle > 0:
            time.sleep(settle)

    def connect_first_keyboard(self):
        self.xdo("key", "Return")

    def wait_connect_ready(self, row=0, timeout=15):
        from Xlib import X, display as xdisplay

        target_display = self.display or os.environ.get("DISPLAY")
        x, y = device_action_point("connect", row=row, width=self.size[0])
        if self.origin is not None:
            x += self.origin[0]
            y += self.origin[1]
        d = xdisplay.Display(target_display)
        try:
            def ready():
                bgrx = d.screen().root.get_image(
                    max(0, x - 10), max(0, y - 7), 21, 15, X.ZPixmap, 0xFFFFFFFF
                ).data
                return bgrx_has_primary_accent(bgrx)

            _poll_until(ready, timeout)
        finally:
            d.close()

    def switch_rail_tab(self, tab, pause=0.35):
        x, y = rail_tab_point(tab, height=self.size[1])
        self.click_point(x, y, pause=pause)

    def click_add_device(self, pause=0.35):
        x, y = add_device_point(width=self.size[0])
        self.click_point(x, y, pause=pause)

    def click_device_action(self, action, row=0, pause=0.35, sync=False):
        x, y = device_action_point(action, row=row, width=self.size[0])
        self.click_point(x, y, pause=pause, sync=sync)

    def click_org_header_action(self, action, pause=0.35, owner=True):
        x, y = org_header_action_point(action, width=self.size[0], owner=owner)
        self.click_point(x, y, pause=pause)

    def click_org_invite(self, pause=0.35):
        x, y = org_invite_point(width=self.size[0])
        self.click_point(x, y, pause=pause)

    def click_member_remove(self, row=1, pause=0.35):
        x, y = member_remove_point(row=row, width=self.size[0])
        self.click_point(x, y, pause=pause)

    def confirm_modal(self, pause=0.35):
        x, y = modal_confirm_point(width=self.size[0], height=self.size[1])
        self.click_point(x, y, pause=pause)

    def modal_scrim_is_clear(self):
        px, py = modal_scrim_probe_point(*self.size)
        return is_modal_scrim_clear(self.window_pixel(px, py))

    def wait_modal_open(self, timeout=4):
        _poll_until(lambda: not self.modal_scrim_is_clear(), timeout)

    def wait_modal_closed(self, timeout=5):
        _poll_until(self.modal_scrim_is_clear, timeout)

    def copy_dialog_code(self, expected_len=43, timeout=4):
        env = os.environ if self.display is None else {**os.environ, "DISPLAY": self.display}
        sp.run(
            ["xclip", "-selection", "clipboard", "-in"],
            input=b"",
            env=env,
            stdout=sp.DEVNULL,
            stderr=sp.DEVNULL,
            check=True,
        )

        def read_clipboard():
            self.xdo("key", "ctrl+c")
            r = sp.run(
                ["xclip", "-selection", "clipboard", "-out"],
                capture_output=True,
                timeout=2,
                env=env,
            )
            text = r.stdout.decode("utf-8", "ignore").strip()
            return text if len(text) == expected_len else None

        code = _poll_until(read_clipboard, timeout, interval=0.08)
        self.xdo("key", "Escape")
        return code

    def is_signed_out(self):
        # Signed-in Hub always paints the 30x30 sapphire-iris brand squircle at (12..42, 12..42).
        if is_brand_blue(self.window_pixel(18, 16)):
            return False
        geom = self.window_geometry()
        wx, wy = int(geom["X"]), int(geom["Y"])
        cx = wx + self.size[0] // 2
        snap = self.capture()
        for dy in range(280, 440, 4):
            if is_primary_accent(snap.getpixel((cx, wy + dy))[:3]):
                return True
        return False

    def open_host_sharing(self, pause=0.35):
        x, y = auth_host_sharing_point(width=self.size[0])
        self.click_point(x, y, pause=pause)

    def enroll_local_host(self, name, code, delay_ms=3, pause=0.6):
        self.xdo("type", name)
        self.xdo("key", "Tab")
        self.xdo("type", "--delay", str(delay_ms), "--", code)
        self.xdo("key", "Return")
        if pause > 0:
            time.sleep(pause)

    def select_sharing_fps(self, fps=120, pause=0.3, has_rail=False):
        x, y = sharing_fps_point(fps, width=self.size[0], has_rail=has_rail)
        self.click_point(x, y, pause=pause)

    def toggle_unattended(self, pause=0.3, has_rail=False):
        x, y = sharing_unattended_point(width=self.size[0], has_rail=has_rail)
        self.click_point(x, y, pause=pause)

    def start_host_sharing(self, via_click=False, pause=0.5, has_rail=False):
        if via_click:
            x, y = sharing_start_point(width=self.size[0], has_rail=has_rail)
            self.click_point(x, y, pause=pause)
        else:
            self.xdo("key", "Return")
            if pause > 0:
                time.sleep(pause)

    def unlink_host(self, confirm=True, pause=0.35):
        x, y = sharing_unlink_point(width=self.size[0])
        self.click_point(x, y, pause=pause)
        if confirm:
            self.confirm_host_unlink(pause=pause)

    def confirm_host_unlink(self, pause=0.35):
        cx, cy = sharing_confirm_unlink_point(width=self.size[0])
        self.click_point(cx, cy, pause=pause)

    def find_aux_window(self, title, expected_size=None):
        return find_aux_window(title, expected_size=expected_size, display=self.display)

    def wait_aux_window(self, title, expected_size=None, timeout=5):
        return _poll_until(lambda: self.find_aux_window(title, expected_size), timeout)

    def wait_aux_closed(self, title, timeout=4):
        _poll_until(lambda: not self.find_aux_window(title), timeout)

    def approve_consent(self, consent_wid=None, screen_width=None, screen_height=800, pause=0.0):
        if consent_wid is not None:
            lx, ly = consent_button_point(allow=True)
            self.click_point(lx, ly, pause=pause, wid=consent_wid)
            return
        assert screen_width is not None, "approve_consent requires consent_wid or screen_width"
        sx, sy = consent_button_point(
            allow=True, screen_width=screen_width, screen_height=screen_height
        )
        self.click_screen(sx, sy, pause=pause)

    def decline_consent(self, consent_wid=None):
        if consent_wid is not None:
            self.xdo("windowfocus", "--sync", consent_wid)
        self.xdo("key", "Escape")

    def stop_sharing_pill(self, screen_width, pause=0.0):
        sx, sy = sharing_pill_button_point("stop", screen_width=screen_width)
        self.click_screen(sx, sy, pause=pause)

    def drag_session_fab(self, target_x, target_y, fullscreen=False, pause=0.25):
        sx, sy = session_fab_point(self.fab_pos, width=self.size[0], height=self.size[1])
        clamped = clamp_fab_pos(target_x, target_y, width=self.size[0], height=self.size[1])
        ex, ey = session_fab_point(clamped, width=self.size[0], height=self.size[1])
        mid_x, mid_y = (sx + ex) // 2, (sy + ey) // 2
        if fullscreen or self.origin is not None or self.wid is None:
            ox, oy = (0, 0) if fullscreen or self.origin is None else self.origin
            self.xdo(
                "mousemove", ox + sx, oy + sy, "mousedown", 1,
                "sleep", "0.05",
                "mousemove", ox + mid_x, oy + mid_y,
                "sleep", "0.05",
                "mousemove", ox + ex, oy + ey,
                "sleep", "0.05",
                "mouseup", 1,
            )
        else:
            self.xdo(
                "mousemove", "--window", self.wid, sx, sy, "mousedown", 1,
                "sleep", "0.05",
                "mousemove", "--window", self.wid, mid_x, mid_y,
                "sleep", "0.05",
                "mousemove", "--window", self.wid, ex, ey,
                "sleep", "0.05",
                "mouseup", 1,
            )
        self.fab_pos = clamped
        self._popover_open = False
        if pause > 0:
            time.sleep(pause)
        return clamped

    def toggle_session_menu(self, fullscreen=False, pos=None, pause=0.25):
        fab = self.fab_pos if pos is None else pos
        fx, fy = session_fab_point(fab, width=self.size[0], height=self.size[1])
        self._popover_open = False
        if fullscreen:
            self.click_screen(fx, fy, pause=pause)
        else:
            self.click_point(fx, fy, pause=pause)

    def close_session_popover(self, pause=0.2):
        self.xdo("key", "Escape")
        self._popover_open = False
        if pause > 0:
            time.sleep(pause)

    def close_session_menu(self, pause=0.25):
        if self._popover_open:
            self.xdo("key", "Escape")
            if pause > 0:
                time.sleep(min(pause, 0.15))
            self._popover_open = False
        self.xdo("key", "Escape")
        if pause > 0:
            time.sleep(pause)

    def click_session_menu(self, control, fullscreen=False, pause=0.0):
        mx, my = session_menu_point(
            control, fab_pos=self.fab_pos, width=self.size[0], height=self.size[1]
        )
        if control in ("keys", "clipboard", "files"):
            self._popover_open = True
        elif control in ("fullscreen", "disconnect"):
            self._popover_open = False
        if fullscreen:
            self.click_screen(mx, my, pause=pause)
        else:
            self.click_point(mx, my, pause=pause)

    def click_session_popover(self, control, fullscreen=False, pause=0.0):
        px, py = session_popover_point(
            control, fab_pos=self.fab_pos, width=self.size[0], height=self.size[1]
        )
        if control in ("key-cad", "key-win", "key-alttab", "key-prtsc", "push", "pull", "upload"):
            self._popover_open = False
        if fullscreen:
            self.click_screen(px, py, pause=pause)
        else:
            self.click_point(px, py, pause=pause)

    def toggle_perf_bar(self, pause=0.25):
        self.xdo("key", "ctrl+shift+m")
        if pause > 0:
            time.sleep(pause)

    def open_session_inbox(self, fullscreen=False, pause=0.4):
        self.toggle_session_menu(fullscreen=fullscreen, pause=0.2)
        self.click_session_menu("files", fullscreen=fullscreen, pause=pause)

    def download_inbox_row(self, row=0, fullscreen=False, pause=0.0):
        x, y = inbox_download_point(
            row=row, fab_pos=self.fab_pos, width=self.size[0], height=self.size[1]
        )
        if fullscreen:
            self.click_screen(x, y, pause=pause)
        else:
            self.click_point(x, y, pause=pause)

    def push_clipboard(self, fullscreen=False, pause=0.0):
        self.toggle_session_menu(fullscreen=fullscreen, pause=0.2)
        self.click_session_menu("clipboard", fullscreen=fullscreen, pause=0.2)
        self.click_session_popover("push", fullscreen=fullscreen, pause=pause)

    def pull_clipboard(self, fullscreen=False, pause=0.0):
        self.toggle_session_menu(fullscreen=fullscreen, pause=0.2)
        self.click_session_menu("clipboard", fullscreen=fullscreen, pause=0.2)
        self.click_session_popover("pull", fullscreen=fullscreen, pause=pause)

    def toggle_fullscreen(self, fullscreen=False, pause=0.0):
        self.toggle_session_menu(fullscreen=fullscreen, pause=0.2)
        self.click_session_menu("fullscreen", fullscreen=fullscreen, pause=pause)

    def disconnect_shortcut(self, desktop=None):
        self.fab_pos = (FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN)
        self._popover_open = False
        shortcut = "ctrl+shift+F12" if desktop == "GNOME" else "ctrl+alt+Escape"
        self.xdo("key", shortcut)

    def canvas_point(self, rx=0.5, ry=0.5, fullscreen=False, source_size=None):
        return canvas_point(
            self.size[0],
            self.size[1],
            rx=rx,
            ry=ry,
            fullscreen=fullscreen,
            source_size=source_size,
        )

    def click_canvas(self, rx=0.5, ry=0.5, fullscreen=False, source_size=None, pause=0.0):
        x, y = self.canvas_point(rx=rx, ry=ry, fullscreen=fullscreen, source_size=source_size)
        if fullscreen:
            self.click_screen(x, y, pause=pause)
        else:
            self.click_point(x, y, pause=pause)

    def drag_canvas(
        self,
        start_rx,
        start_ry,
        end_rx,
        end_ry,
        after_rx=None,
        after_ry=None,
        source_size=None,
    ):
        assert self.wid is not None, "drag_canvas requires X11 wid"
        sx, sy = self.canvas_point(start_rx, start_ry, source_size=source_size)
        ex, ey = self.canvas_point(end_rx, end_ry, source_size=source_size)
        cmd = [
            "mousemove", "--window", self.wid, sx, sy, "mousedown", 1,
            "mousemove", "--window", self.wid, ex, ey, "mouseup", 1,
        ]
        if after_rx is not None and after_ry is not None:
            ax, ay = self.canvas_point(after_rx, after_ry, source_size=source_size)
            cmd.extend(["mousemove", "--window", self.wid, ax, ay])
        self.xdo(*cmd)

    def capture(self, dest=None):
        from PIL import Image, ImageGrab

        if self.use_grim:
            raw = sp.check_output(["grim", "-t", "ppm", "-"], env=self.wayland_env)
            img = Image.open(BytesIO(raw))
        else:
            target_display = self.display or os.environ["DISPLAY"]
            img = ImageGrab.grab(xdisplay=target_display)
        if dest is not None:
            path = Path(dest)
            path.parent.mkdir(parents=True, exist_ok=True)
            img.save(path)
        return img

    def screen_pixel(self, xy=DEFAULT_SCREEN_CANVAS_PROBE):
        return self.capture().getpixel(xy)[:3]

    def window_pixel(self, wx, wy):
        if self.origin is not None:
            return self.capture().getpixel((self.origin[0] + wx, self.origin[1] + wy))[:3]
        geom = self.window_geometry()
        return self.capture().getpixel((int(geom["X"]) + wx, int(geom["Y"]) + wy))[:3]

    def canvas_has_channel(self, index, xy=DEFAULT_SCREEN_CANVAS_PROBE):
        return is_dominant_channel(self.screen_pixel(xy), index)

    def hub_is_visible(self, xy=DEFAULT_SCREEN_CANVAS_PROBE):
        return is_hub_background(self.screen_pixel(xy))

    def release_outside_video(self):
        rx, ry = session_release_point(height=self.size[1])
        assert self.wid is not None, "release_outside_video requires X11 wid"
        self.xdo("mousemove", "--window", self.wid, rx, ry, "mouseup", 1)

    def fullscreen_top_is_video(self):
        r, _g, b = self.screen_pixel(FULLSCREEN_TOP_PROBE)
        return r < 100 and b > 170

    def menu_overlay_is_visible(self, fullscreen=False):
        mx, my = compute_overlay_layout(self.fab_pos, self.size)["menu"]
        probe = (mx + 148, my + 189)
        rgb = self.screen_pixel(probe) if fullscreen else self.window_pixel(*probe)
        return is_twilight_slate(rgb)

    def save_native_screenshot(self, name):
        return self.capture(ART / f"native-{name}.png")


@contextmanager
def launch_gpui(
    work,
    url,
    connect=True,
    user="alice",
    password=DEFAULT_PASSWORD,
    display=None,
    env=None,
    settle=3.0,
    login_settle=1.0,
):
    work_dir = Path(work)
    app_env = {"RAYDESK_SERVER": url, "HOME": str(work_dir), **(env or {})}
    if display is not None:
        app_env["DISPLAY"] = display
    output = nullcontext()
    if os.getenv("EXPECT_XSHM") in ("image", "pixmap"):
        app_env["RAYDESK_RENDER_LOG"] = "1"
        output = (work_dir / "viewer.log").open("w")
    with output as log, process(BIN / "raydesk", env=app_env, stderr=log) as app_proc:
        drv = GpuiDriver(display=display)
        wid = drv.wait_main_window(app_proc, timeout=20)
        print(drv.xdo("getwindowgeometry", wid))
        if settle > 0:
            time.sleep(settle)
        drv.save_native_screenshot("login")
        drv.login_keyboard(user=user, password=password, settle=login_settle)
        drv.save_native_screenshot("devices")
        if connect:
            drv.connect_first_keyboard()
        yield drv
