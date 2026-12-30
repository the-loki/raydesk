"""Drives Raydesk's own windows under X11 and nested Wayland."""
from contextlib import closing, contextmanager, nullcontext
from io import BytesIO
from pathlib import Path
import os
import subprocess as sp
import time

from gpui_geometry import (
    DEFAULT_SCREEN_CANVAS_PROBE,
    FAB_DEFAULT_ORIGIN,
    FULLSCREEN_TOP_PROBE,
    LAUNCHER_SIZE,
    add_device_point,
    canvas_point,
    clamp_fab_pos,
    compute_overlay_layout,
    consent_button_point,
    device_action_point,
    inbox_download_point,
    member_remove_point,
    modal_confirm_point,
    modal_scrim_probe_point,
    org_header_action_point,
    org_invite_point,
    rail_tab_point,
    session_fab_point,
    session_menu_point,
    session_popover_point,
    session_release_point,
    sharing_confirm_unlink_point,
    sharing_fps_point,
    sharing_pill_button_point,
    sharing_start_point,
    sharing_unattended_point,
    sharing_unlink_point,
)
from gpui_probes import (
    bgrx_has_primary_accent,
    is_brand_blue,
    is_dominant_channel,
    is_hub_background,
    is_modal_scrim_clear,
    is_primary_accent,
    is_twilight_slate,
)
from harness import ART, BIN, DEFAULT_PASSWORD, process, wait_for

MAIN_WINDOW_PATTERN = "^Raydesk$"
SHARING_PILL_TITLE = "Raydesk 共享"
CONSENT_CARD_TITLE = "Raydesk 授权"


def xdo(*args, display=None):
    env = os.environ if display is None else {**os.environ, "DISPLAY": display}
    return sp.check_output(
        ["xdotool", *map(str, args)],
        text=True,
        env=env,
        stderr=sp.DEVNULL,
    ).strip()


def close_window(wid, display=None):
    """Press the close button of a window, which asks its program to close it."""
    from Xlib import X
    from Xlib.display import Display
    from Xlib.protocol.event import ClientMessage

    with closing(Display(display)) as d:
        window = d.create_resource_object("window", int(wid))
        protocols, delete = d.intern_atom("WM_PROTOCOLS"), d.intern_atom("WM_DELETE_WINDOW")
        window.send_event(ClientMessage(window=window, client_type=protocols, data=(32, [delete, X.CurrentTime, 0, 0, 0])))
        d.sync()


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

        found = wait_for(visible, timeout)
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

    def login_keyboard(self, user="alice", password=DEFAULT_PASSWORD):
        """Types the credentials. Keys pressed before the server has answered are lost."""
        self.xdo("type", user)
        self.xdo("key", "Tab")
        self.xdo("type", password)
        self.xdo("key", "Return")

    def connect_first_keyboard(self):
        self.xdo("key", "Return")

    def wait_connect_ready(self, row=0, timeout=15):
        from Xlib import X, display as xdisplay

        target_display = self.display or os.environ.get("DISPLAY")
        ox, oy = self.screen_origin()
        x, y = device_action_point("connect", row=row, width=self.size[0])
        x, y = ox + x, oy + y
        d = xdisplay.Display(target_display)
        try:
            def ready():
                bgrx = d.screen().root.get_image(
                    max(0, x - 10), max(0, y - 7), 21, 15, X.ZPixmap, 0xFFFFFFFF
                ).data
                return bgrx_has_primary_accent(bgrx)

            wait_for(ready, timeout)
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
        wait_for(lambda: not self.modal_scrim_is_clear(), timeout)

    def wait_modal_closed(self, timeout=5):
        wait_for(self.modal_scrim_is_clear, timeout)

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

        code = wait_for(read_clipboard, timeout, interval=0.08)
        self.xdo("key", "Escape")
        return code

    def is_signed_in(self):
        # Signed-in Hub always paints the 30x30 sapphire-iris brand squircle at (12..42, 12..42).
        return is_brand_blue(self.window_pixel(18, 16))

    def is_signed_out(self):
        if self.is_signed_in():
            return False
        wx, wy = self.screen_origin()
        cx = wx + self.size[0] // 2
        snap = self.capture()
        for dy in range(280, 440, 4):
            if is_primary_accent(snap.getpixel((cx, wy + dy))[:3]):
                return True
        return False

    def enroll_local_host(self, name, code=None, pause=0.6):
        """Enroll this machine. Only members need a code from an owner of the organization."""
        self.xdo("type", name)
        if code is not None:
            self.xdo("key", "Tab")
            self.xdo("type", "--delay", "3", "--", code)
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

    def unlink_host(self, pause=0.35):
        x, y = sharing_unlink_point(width=self.size[0])
        self.click_point(x, y, pause=pause)

    def confirm_host_unlink(self, pause=0.35):
        cx, cy = sharing_confirm_unlink_point(width=self.size[0])
        self.click_point(cx, cy, pause=pause)

    def find_aux_window(self, title, expected_size=None):
        return find_aux_window(title, expected_size=expected_size, display=self.display)

    def wait_aux_window(self, title, expected_size=None, timeout=5):
        return wait_for(lambda: self.find_aux_window(title, expected_size), timeout)

    def wait_aux_closed(self, title, timeout=4):
        wait_for(lambda: not self.find_aux_window(title), timeout)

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

    def drag_session_fab(self, target_x, target_y, pause=0.25):
        sx, sy = session_fab_point(self.fab_pos, width=self.size[0], height=self.size[1])
        clamped = clamp_fab_pos(target_x, target_y, width=self.size[0], height=self.size[1])
        ex, ey = session_fab_point(clamped, width=self.size[0], height=self.size[1])
        mid_x, mid_y = (sx + ex) // 2, (sy + ey) // 2
        if self.origin is not None or self.wid is None:
            ox, oy = self.origin or (0, 0)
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

    def click_session_popover(self, control, pause=0.0):
        px, py = session_popover_point(
            control, fab_pos=self.fab_pos, width=self.size[0], height=self.size[1]
        )
        if control in ("key-cad", "key-win", "key-alttab", "key-prtsc", "push", "pull", "upload"):
            self._popover_open = False
        self.click_point(px, py, pause=pause)

    def toggle_perf_bar(self, pause=0.25):
        self.xdo("key", "ctrl+shift+m")
        if pause > 0:
            time.sleep(pause)

    def open_session_inbox(self, pause=0.4):
        self.toggle_session_menu(pause=0.2)
        self.click_session_menu("files", pause=pause)

    def download_inbox_row(self, row=0, pause=0.0):
        x, y = inbox_download_point(
            row=row, fab_pos=self.fab_pos, width=self.size[0], height=self.size[1]
        )
        self.click_point(x, y, pause=pause)

    def push_clipboard(self, pause=0.0):
        self.toggle_session_menu(pause=0.2)
        self.click_session_menu("clipboard", pause=0.2)
        self.click_session_popover("push", pause=pause)

    def pull_clipboard(self, pause=0.0):
        self.toggle_session_menu(pause=0.2)
        self.click_session_menu("clipboard", pause=0.2)
        self.click_session_popover("pull", pause=pause)

    def toggle_fullscreen(self, pause=0.0):
        self.toggle_session_menu(pause=0.2)
        self.click_session_menu("fullscreen", pause=pause)

    def disconnect_shortcut(self, desktop=None):
        self.fab_pos = (FAB_DEFAULT_ORIGIN, FAB_DEFAULT_ORIGIN)
        self._popover_open = False
        shortcut = "ctrl+shift+F12" if desktop == "GNOME" else "ctrl+alt+Escape"
        self.xdo("key", shortcut)

    def canvas_point(self, rx=0.5, ry=0.5, source_size=None):
        return canvas_point(*self.size, rx=rx, ry=ry, source_size=source_size)

    def click_canvas(self, rx=0.5, ry=0.5, fullscreen=False, source_size=None, pause=0.0):
        x, y = self.canvas_point(rx=rx, ry=ry, source_size=source_size)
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

    def screen_origin(self):
        if self.origin is not None:
            return self.origin
        if self.wid is None:
            return (0, 0)
        from Xlib.display import Display

        # xdotool counts the frame of a window manager twice.
        with closing(Display(self.display)) as d:
            window = d.create_resource_object("window", int(self.wid))
            at = d.screen().root.translate_coords(window, 0, 0)
            return at.x, at.y

    def window_pixel(self, wx, wy):
        ox, oy = self.screen_origin()
        return self.capture().getpixel((ox + wx, oy + wy))[:3]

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
        wait_for(drv.is_signed_out, 15)
        drv.save_native_screenshot("login")
        drv.login_keyboard(user=user, password=password)
        wait_for(drv.is_signed_in, 15)
        if connect:
            drv.wait_connect_ready()
        drv.save_native_screenshot("devices")
        if connect:
            drv.connect_first_keyboard()
        yield drv

