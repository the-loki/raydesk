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
FAB_SIZE = 34
FAB_MARGIN = 12
MENU_WIDTH = 256
SHARING_PILL_SIZE = (288, 38)
SHARING_PILL_FILE_SIZE = (288, 64)
CONSENT_CARD_SIZE = (324, 186)
FLOATING_RIGHT_MARGIN = 12
SHARING_PILL_TOP_MARGIN = 12
CONSENT_RIGHT_MARGIN = 16
CONSENT_BOTTOM_MARGIN = 16
DISCONNECT_ANCHOR_RGB = (225, 29, 72)

MAIN_WINDOW_PATTERN = "^Raydesk$"
SHARING_PILL_TITLE = "Raydesk 共享"
CONSENT_CARD_TITLE = "Raydesk 授权"

DEFAULT_SCREEN_CANVAS_PROBE = (352, 320)
FULLSCREEN_TOP_PROBE = (576, 22)
MENU_OVERLAY_PROBE = (140, 120)

_SESSION_MENU_POINTS = {
    "perf": (140, 113),
    "key-cad": (80, 163),
    "key-win": (200, 163),
    "key-alttab": (80, 191),
    "key-prtsc": (200, 191),
    "push": (80, 241),
    "pull": (200, 241),
    "upload": (80, 291),
    "files": (200, 291),
    "fullscreen": (80, 324),
    "dock": (200, 324),
    "disconnect": (140, 354),
}


def session_fab_point(dock="top-left", width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    half = FAB_SIZE // 2
    max_x = max(FAB_MARGIN, width - FAB_SIZE - FAB_MARGIN)
    max_y = max(FAB_MARGIN, height - FAB_SIZE - FAB_MARGIN)
    mid_x = max(FAB_MARGIN, min(max_x, (width - FAB_SIZE) // 2))
    origins = {
        "top-left": (FAB_MARGIN, FAB_MARGIN),
        "top-center": (mid_x, FAB_MARGIN),
        "top-right": (max_x, FAB_MARGIN),
        "bottom-left": (FAB_MARGIN, max_y),
        "bottom-center": (mid_x, max_y),
        "bottom-right": (max_x, max_y),
    }
    if dock not in origins:
        raise ValueError(f"unknown fab dock: {dock}")
    ox, oy = origins[dock]
    return (ox + half, oy + half)


def session_menu_point(control):
    if control not in _SESSION_MENU_POINTS:
        raise ValueError(f"unknown session menu control: {control}")
    return _SESSION_MENU_POINTS[control]


def inbox_download_point(row=0):
    return (235, 325 + row * 27)


def centered_origin(
    screen_width,
    screen_height,
    window_width=LAUNCHER_SIZE[0],
    window_height=LAUNCHER_SIZE[1],
):
    return ((screen_width - window_width) // 2, (screen_height - window_height) // 2)


def auth_host_sharing_point(width=LAUNCHER_SIZE[0]):
    return (width - 100, 29)


def auth_theme_toggle_point(width=LAUNCHER_SIZE[0]):
    return (width - 31, 29)


def sharing_theme_toggle_point(width=LAUNCHER_SIZE[0]):
    return (width - 31, 29)


def sharing_back_point(width=LAUNCHER_SIZE[0]):
    return (width - 96, 29)


def rail_tab_point(tab, height=LAUNCHER_SIZE[1]):
    cx = RAIL_WIDTH // 2
    top_tabs = {
        "devices": 74,
        "org": 118,
        "sharing": 162,
        "palette": 206,
    }
    if tab in top_tabs:
        return (cx, top_tabs[tab])
    bottom_offsets = {
        "theme": 133,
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


def is_cloud_slate_light(rgb):
    return rgb[0] > 220 and rgb[1] > 220 and rgb[2] > 225


def is_obsidian_dark(rgb):
    return rgb[0] < 38 and rgb[1] < 44 and rgb[2] < 58


# Compatibility aliases.
is_porcelain_light = is_cloud_slate_light
is_graphite_dark = is_obsidian_dark


def is_hub_background(rgb):
    return is_cloud_slate_light(rgb) or is_obsidian_dark(rgb)


def is_modal_scrim_clear(rgb):
    light_clear = rgb[0] >= 230 and rgb[1] >= 230 and rgb[2] >= 235
    dark_clear = 10 <= rgb[0] <= 24 and 13 <= rgb[1] <= 26 and 20 <= rgb[2] <= 38
    return light_clear or dark_clear


def is_primary_accent(rgb):
    return 45 <= rgb[0] <= 115 and 75 <= rgb[1] <= 145 and rgb[2] > 205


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
                bgrx = d.screen().root.get_image(x, y, 1, 1, X.ZPixmap, 0xFFFFFFFF).data
                return is_primary_accent((bgrx[2], bgrx[1], bgrx[0]))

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
        # Signed-in Hub always paints the 32x32 indigo brand squircle at (11..43, 12..44).
        if is_primary_accent(self.window_pixel(18, 16)):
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

    def toggle_sharing_theme(self, pause=0.35):
        x, y = sharing_theme_toggle_point(width=self.size[0])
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

    def toggle_session_menu(self, fullscreen=False, dock="top-left", pause=0.25):
        fx, fy = session_fab_point(dock=dock, width=self.size[0], height=self.size[1])
        if fullscreen:
            self.click_screen(fx, fy, pause=pause)
        else:
            self.click_point(fx, fy, pause=pause)

    def close_session_menu(self, pause=0.25):
        self.xdo("key", "Escape")
        if pause > 0:
            time.sleep(pause)

    def click_session_menu(self, control, fullscreen=False, pause=0.0):
        mx, my = session_menu_point(control)
        if fullscreen:
            self.click_screen(mx, my, pause=pause)
        else:
            self.click_point(mx, my, pause=pause)

    def toggle_perf_bar(self, pause=0.25):
        self.xdo("key", "ctrl+shift+m")
        if pause > 0:
            time.sleep(pause)

    def open_session_inbox(self, fullscreen=False, pause=0.4):
        self.toggle_session_menu(fullscreen=fullscreen, pause=0.2)
        self.click_session_menu("files", fullscreen=fullscreen, pause=pause)

    def download_inbox_row(self, row=0, fullscreen=False, pause=0.0):
        x, y = inbox_download_point(row=row)
        if fullscreen:
            self.click_screen(x, y, pause=pause)
        else:
            self.click_point(x, y, pause=pause)

    def push_clipboard(self, fullscreen=False, pause=0.0):
        self.toggle_session_menu(fullscreen=fullscreen, pause=0.2)
        self.click_session_menu("push", fullscreen=fullscreen, pause=pause)

    def pull_clipboard(self, fullscreen=False, pause=0.0):
        self.toggle_session_menu(fullscreen=fullscreen, pause=0.2)
        self.click_session_menu("pull", fullscreen=fullscreen, pause=pause)

    def toggle_fullscreen(self, fullscreen=False, pause=0.0):
        self.toggle_session_menu(fullscreen=fullscreen, pause=0.2)
        self.click_session_menu("fullscreen", fullscreen=fullscreen, pause=pause)

    def disconnect_shortcut(self, desktop=None):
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
        rgb = (
            self.screen_pixel(MENU_OVERLAY_PROBE)
            if fullscreen
            else self.window_pixel(*MENU_OVERLAY_PROBE)
        )
        return is_obsidian_dark(rgb)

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
