"""Authoritative GPUI window geometry, surface probes, and semantic actions."""
from contextlib import closing, contextmanager, nullcontext
from io import BytesIO
from pathlib import Path
import os
import subprocess as sp
import time

from harness import ART, BIN, DEFAULT_PASSWORD, process

LAUNCHER_SIZE = (780, 520)
RAIL_WIDTH = 52
SESSION_BAR_HEIGHT = 26
AUTH_BAR_HEIGHT = 32
SHARING_PILL_SIZE = (276, 36)
SHARING_PILL_FILE_SIZE = (276, 58)
CONSENT_CARD_SIZE = (308, 172)
FLOATING_RIGHT_MARGIN = 12
SHARING_PILL_TOP_MARGIN = 12
CONSENT_CARD_TOP_MARGIN = 56
DISCONNECT_ANCHOR_RGB = (225, 29, 72)

MAIN_WINDOW_PATTERN = "^Raydesk$"
SHARING_PILL_TITLE = "Raydesk 共享"
CONSENT_CARD_TITLE = "Raydesk 授权"

DEFAULT_SCREEN_CANVAS_PROBE = (352, 320)
FULLSCREEN_TOP_PROBE = (340, 20)

_SESSION_RIGHT_OFFSETS = {
    "disconnect": 34,
    "fullscreen": 95,
    "files": 150,
    "pull": 215,
    "push": 291,
    "keys": 356,
    "theme": 396,
}


def session_bar_point(control, width=LAUNCHER_SIZE[0]):
    if control == "telemetry":
        return (190, SESSION_BAR_HEIGHT // 2)
    if control not in _SESSION_RIGHT_OFFSETS:
        raise ValueError(f"unknown session bar control: {control}")
    return (width - _SESSION_RIGHT_OFFSETS[control], SESSION_BAR_HEIGHT // 2)


def session_bar_offset_from_disconnect(control):
    if control not in _SESSION_RIGHT_OFFSETS:
        raise ValueError(f"unknown right-anchored session bar control: {control}")
    return _SESSION_RIGHT_OFFSETS[control] - _SESSION_RIGHT_OFFSETS["disconnect"]


def anchor_session_bar_point(anchor_xy, control):
    ax, ay = anchor_xy
    return (ax - session_bar_offset_from_disconnect(control), ay)


def fullscreen_trigger_point(screen_width):
    return (screen_width // 2, 1)


def fullscreen_capsule_point(control, screen_width):
    if control == "telemetry":
        return (screen_width // 2 - 340 + 190, 20)
    if control not in _SESSION_RIGHT_OFFSETS:
        raise ValueError(f"unknown fullscreen capsule control: {control}")
    effective_right = screen_width // 2 + 338
    return (effective_right - _SESSION_RIGHT_OFFSETS[control], 20)


def inbox_download_point(row=0, width=LAUNCHER_SIZE[0], fullscreen=False):
    top_offset = 8 if fullscreen else 0
    return (width - 46, 126 + top_offset + row * 35)


def centered_origin(
    screen_width,
    screen_height,
    window_width=LAUNCHER_SIZE[0],
    window_height=LAUNCHER_SIZE[1],
):
    return ((screen_width - window_width) // 2, (screen_height - window_height) // 2)


def auth_host_sharing_point(width=LAUNCHER_SIZE[0]):
    return (width - 53, AUTH_BAR_HEIGHT // 2)


def auth_theme_toggle_point(width=LAUNCHER_SIZE[0]):
    return (width - 112, AUTH_BAR_HEIGHT // 2)


def sharing_theme_toggle_point(width=LAUNCHER_SIZE[0]):
    return (width - 104, AUTH_BAR_HEIGHT // 2)


def sharing_back_point(width=LAUNCHER_SIZE[0]):
    return (width - 49, AUTH_BAR_HEIGHT // 2)


def rail_tab_point(tab, height=LAUNCHER_SIZE[1]):
    cx = RAIL_WIDTH // 2
    top_tabs = {
        "devices": 60,
        "org": 98,
        "sharing": 136,
        "palette": 174,
    }
    if tab in top_tabs:
        return (cx, top_tabs[tab])
    bottom_offsets = {
        "theme": 123,
        "password": 87,
        "logout": 24,
    }
    if tab in bottom_offsets:
        return (cx, height - bottom_offsets[tab])
    raise ValueError(f"unknown rail tab: {tab}")


def add_device_point(width=LAUNCHER_SIZE[0]):
    return (width - 58, 31)


def org_header_action_point(action, width=LAUNCHER_SIZE[0]):
    offsets = {"create": 145, "join": 57}
    if action not in offsets:
        raise ValueError(f"unknown org header action: {action}")
    return (width - offsets[action], 31)


def org_invite_point(width=LAUNCHER_SIZE[0]):
    return (width - 70, 82)


def device_action_point(action, row=0, width=LAUNCHER_SIZE[0]):
    offsets = {"connect": 54, "forget": 109, "rename": 163}
    if action not in offsets:
        raise ValueError(f"unknown device action: {action}")
    return (width - offsets[action], 80 + row * 42)


def member_remove_point(row=1, width=LAUNCHER_SIZE[0]):
    return (width - 51, 134 + row * 38)


def modal_confirm_point(width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    return (width // 2 + 132, height // 2 + 30)


def sharing_fps_point(fps, width=LAUNCHER_SIZE[0]):
    dx = {30: -107, 60: 0, 120: 107}
    if fps not in dx:
        raise ValueError(f"unknown sharing fps preset: {fps}")
    return (width // 2 + dx[fps], 171)


def sharing_unattended_point(width=LAUNCHER_SIZE[0]):
    return (width // 2, 208)


def sharing_start_point(width=LAUNCHER_SIZE[0]):
    return (width // 2, 247)


def sharing_unlink_point(width=LAUNCHER_SIZE[0]):
    return (width // 2, 284)


def sharing_confirm_unlink_point(width=LAUNCHER_SIZE[0]):
    return (width // 2, 203)


def floating_window_origin(screen_width, kind="pill"):
    if kind == "pill":
        return (
            screen_width - FLOATING_RIGHT_MARGIN - SHARING_PILL_SIZE[0],
            SHARING_PILL_TOP_MARGIN,
        )
    if kind == "consent":
        return (
            screen_width - FLOATING_RIGHT_MARGIN - CONSENT_CARD_SIZE[0],
            CONSENT_CARD_TOP_MARGIN,
        )
    raise ValueError(f"unknown floating window kind: {kind}")


def consent_button_point(allow=True, screen_width=None):
    lx, ly = (227, 147) if allow else (81, 147)
    if screen_width is None:
        return (lx, ly)
    ox, oy = floating_window_origin(screen_width, "consent")
    return (ox + lx, oy + ly)


def sharing_pill_button_point(action="stop", screen_width=None):
    points = {"stop": (245, 18), "main": (199, 18)}
    if action not in points:
        raise ValueError(f"unknown sharing pill action: {action}")
    lx, ly = points[action]
    if screen_width is None:
        return (lx, ly)
    ox, oy = floating_window_origin(screen_width, "pill")
    return (ox + lx, oy + ly)


def consent_surface_probe_point(screen_width=None):
    lx, ly = (15, 74)
    if screen_width is None:
        return (lx, ly)
    ox, oy = floating_window_origin(screen_width, "consent")
    return (ox + lx, oy + ly)


def auth_surface_probe_point():
    return (60, 260)


def hub_surface_probe_point(width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    return (width // 2 + 10, height - 100)


def modal_scrim_probe_point(width=LAUNCHER_SIZE[0], height=LAUNCHER_SIZE[1]):
    return (width - 24, height - 24)


def window_canvas_probe_point(width=800, height=626, fullscreen=False):
    return canvas_point(width, height, 0.4125, 0.4567, fullscreen=fullscreen)


def window_size_for_canvas(canvas_width, canvas_height, fullscreen=False):
    bar = 0 if fullscreen else SESSION_BAR_HEIGHT
    return (canvas_width, canvas_height + bar)


def session_bar_release_point():
    return (12, SESSION_BAR_HEIGHT // 2)


def direct_surface_bounds(width, height, source_size=(800, 600), fullscreen=False):
    top = 0 if fullscreen else SESSION_BAR_HEIGHT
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
    top = 0 if fullscreen else SESSION_BAR_HEIGHT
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


def is_porcelain_light(rgb):
    return rgb[0] > 215 and rgb[1] > 215 and rgb[2] > 215


def is_graphite_dark(rgb):
    return rgb[0] < 45 and rgb[1] < 45 and rgb[2] < 50


def is_hub_background(rgb):
    return (rgb[0] >= 220 and rgb[1] >= 220 and rgb[2] >= 220) or (
        rgb[0] < 60 and rgb[2] >= rgb[0]
    )


def is_modal_scrim_clear(rgb):
    light_clear = rgb[0] >= 230 and rgb[1] >= 230 and rgb[2] >= 230
    dark_clear = 15 <= rgb[0] <= 30 and 15 <= rgb[1] <= 32 and 18 <= rgb[2] <= 36
    return light_clear or dark_clear


def is_primary_accent(rgb):
    return rgb[0] < 65 and 75 < rgb[1] < 130 and rgb[2] > 205


def is_dominant_channel(rgb, index, high=150, low=115):
    return (
        rgb[index] > high
        and rgb[(index + 1) % 3] < low
        and rgb[(index + 2) % 3] < low
    )


def locate_disconnect_anchor(image, min_pixels=100):
    target = DISCONNECT_ANCHOR_RGB
    try:
        import numpy as np

        arr = np.asarray(image)
        if arr.ndim == 3 and arr.shape[2] >= 3:
            ys, xs = np.where(np.all(arr[:, :, :3] == target, axis=2))
            assert len(ys) > min_pixels, f"disconnect anchor matched {len(ys)} pixels"
            return (int((xs.min() + xs.max()) / 2), int((ys.min() + ys.max()) / 2))
    except (ImportError, TypeError, ValueError):
        pass

    width, height = image.size
    xs = []
    ys = []
    for y in range(height):
        for x in range(width):
            if image.getpixel((x, y))[:3] == target:
                xs.append(x)
                ys.append(y)
    assert len(ys) > min_pixels, f"disconnect anchor matched {len(ys)} pixels"
    return (int((min(xs) + max(xs)) / 2), int((min(ys) + max(ys)) / 2))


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
                return bgrx[0] > 190 and bgrx[1] < 125 and bgrx[2] < 80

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

    def click_org_header_action(self, action, pause=0.35):
        x, y = org_header_action_point(action, width=self.size[0])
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

    def select_sharing_fps(self, fps=120, pause=0.3):
        x, y = sharing_fps_point(fps, width=self.size[0])
        self.click_point(x, y, pause=pause)

    def toggle_unattended(self, pause=0.3):
        x, y = sharing_unattended_point(width=self.size[0])
        self.click_point(x, y, pause=pause)

    def start_host_sharing(self, via_click=False, pause=0.5):
        if via_click:
            x, y = sharing_start_point(width=self.size[0])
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

    def approve_consent(self, consent_wid=None, screen_width=None, pause=0.0):
        if consent_wid is not None:
            lx, ly = consent_button_point(allow=True)
            self.click_point(lx, ly, pause=pause, wid=consent_wid)
            return
        assert screen_width is not None, "approve_consent requires consent_wid or screen_width"
        sx, sy = consent_button_point(allow=True, screen_width=screen_width)
        self.click_screen(sx, sy, pause=pause)

    def decline_consent(self, consent_wid=None):
        if consent_wid is not None:
            self.xdo("windowfocus", "--sync", consent_wid)
        self.xdo("key", "Escape")

    def stop_sharing_pill(self, screen_width, pause=0.0):
        sx, sy = sharing_pill_button_point("stop", screen_width=screen_width)
        self.click_screen(sx, sy, pause=pause)

    def detect_session_anchor(self, min_pixels=100):
        return locate_disconnect_anchor(self.capture(), min_pixels=min_pixels)

    def _click_session_bar(self, control, anchor=None, pause=0.0):
        if anchor is not None:
            sx, sy = anchor_session_bar_point(anchor, control)
            self.click_screen(sx, sy, pause=pause)
            return
        x, y = session_bar_point(control, width=self.size[0])
        self.click_point(x, y, pause=pause)

    def toggle_telemetry_popover(self, pause=0.35):
        self._click_session_bar("telemetry", pause=pause)

    def toggle_session_files(self, anchor=None, pause=0.35):
        self._click_session_bar("files", anchor=anchor, pause=pause)

    def download_inbox_row(self, row=0, fullscreen=False, pause=0.0):
        x, y = inbox_download_point(row=row, width=self.size[0], fullscreen=fullscreen)
        self.click_point(x, y, pause=pause)

    def push_clipboard(self, anchor=None, pause=0.0):
        self._click_session_bar("push", anchor=anchor, pause=pause)

    def pull_clipboard(self, anchor=None, pause=0.0):
        self._click_session_bar("pull", anchor=anchor, pause=pause)

    def reveal_fullscreen_overlay(self, screen_width):
        tx, ty = fullscreen_trigger_point(screen_width)
        self.xdo("mousemove", tx, ty)

    def toggle_fullscreen(self, exit_overlay=False, screen_width=None, anchor=None, pause=0.0):
        if exit_overlay:
            assert screen_width is not None, "exit_overlay requires screen_width"
            sx, sy = fullscreen_capsule_point("fullscreen", screen_width)
            self.click_screen(sx, sy, pause=pause)
            return
        self._click_session_bar("fullscreen", anchor=anchor, pause=pause)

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

    def release_in_session_bar(self):
        rx, ry = session_bar_release_point()
        assert self.wid is not None, "release_in_session_bar requires X11 wid"
        self.xdo("mousemove", "--window", self.wid, rx, ry, "mouseup", 1)

    def fullscreen_top_is_video(self):
        r, _g, b = self.screen_pixel(FULLSCREEN_TOP_PROBE)
        return r < 100 and b > 170

    def fullscreen_top_is_overlay(self):
        r, g, b = self.screen_pixel(FULLSCREEN_TOP_PROBE)
        return (r > 200 and b > 200) or (r < 45 and g < 80)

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

