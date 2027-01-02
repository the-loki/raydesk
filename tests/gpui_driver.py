"""Drives Raydesk's own windows under X11 and nested Wayland."""
from contextlib import closing, contextmanager, nullcontext
from io import BytesIO
from pathlib import Path
import os
import re
import subprocess as sp
import time

from gpui_geometry import (
    DEFAULT_SCREEN_CANVAS_PROBE,
    FAB_DEFAULT_ORIGIN,
    FULLSCREEN_TOP_PROBE,
    LAUNCHER_SIZE,
    SHEET_GAP,
    TITLE_HEIGHT,
    POPOVER_SIZES,
    account_point,
    address_point,
    canvas_point,
    clamp_fab_pos,
    compute_overlay_layout,
    computer_point,
    elsewhere_point,
    empty_add_point,
    form_point,
    hub_surface_probe_point,
    inbox_download_point,
    modal_scrim_probe_point,
    picture_choice_point,
    removal_confirm_point,
    session_fab_point,
    session_menu_point,
    session_popover_point,
    session_release_point,
    settings_point,
    title_probe_point,
    sharing_pill_stop_point,
    side_point,
)
from gpui_probes import (
    is_account,
    is_controlled,
    is_dominant_channel,
    is_floating_surface,
    is_green,
    is_hub_background,
    is_on,
    is_yellow,
)
from harness import ART, BIN, DEFAULT_PASSWORD, process, wait_for

MAIN_WINDOW_PATTERN = "^Raydesk$"
SHARING_PILL_TITLE = "Raydesk 共享"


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
        # Whether the other computer offers resolutions, which adds a line to the menu.
        self.offers_screen = True
        self._popover_open = False
        self._own_frame = None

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

    def open_page(self, page, pause=0.3):
        """`home`, or a page of the settings: `sharing`, `account`, `server` or `program`."""
        if not self.is_ready():
            self.click_side("back")
        if page == "home":
            return
        if page in ("account", "server"):
            return self.click_side(page, pause=pause)
        self.click_side("settings", pause=pause)
        if page == "program":
            self.click_side("program-page", pause=pause)

    def open_login(self, timeout=15):
        """Nothing asks for an account before someone wants to use one."""
        wait_for(self.is_ready, timeout)
        time.sleep(0.2)
        self.open_page("account", pause=0.2)

    def sign_in(self, user="alice", password=DEFAULT_PASSWORD, timeout=15):
        self.open_login(timeout)
        self.login_keyboard(user, password)
        wait_for(self.is_signed_in, timeout)

    def login_keyboard(self, user="alice", password=DEFAULT_PASSWORD):
        """Types the credentials. Keys pressed before the server has answered are lost."""
        self.xdo("key", "ctrl+a")
        self.xdo("type", user)
        self.xdo("key", "Tab")
        self.xdo("key", "ctrl+a")
        self.xdo("type", password)
        self.xdo("key", "Return")

    def has_own_frame(self):
        """Whether the window draws its frame itself. It does not say so while a dialog is open."""
        if self._own_frame is None and self.hub_is_visible():
            self._own_frame = is_hub_background(self.window_pixel(*title_probe_point(self.size[0])))
        return self._own_frame

    def _lower(self):
        """How much lower everything in the sheet is then."""
        return TITLE_HEIGHT - SHEET_GAP if self.has_own_frame() else 0

    def click_in_sheet(self, x, y, pause=0.0, sync=False):
        self.click_point(x, y + self._lower(), pause=pause, sync=sync)

    def click_form(self, control, pause=0.2):
        self.click_in_sheet(*form_point(control), pause=pause)

    def connect_first(self, index=0, pause=0.0):
        self.click_computer("connect", index, pause=pause)

    def wait_connect_ready(self, index=0, timeout=15):
        """Waits for the green light of a computer on the first page."""
        x, y = computer_point("light", index, self.size[0])
        wait_for(lambda: is_green(self.window_pixel(x, y + self._lower())), timeout)

    def click_computer(self, action, index=0, pause=0.35, sync=False):
        self.click_in_sheet(*computer_point(action, index, self.size[0]), pause=pause, sync=sync)

    def choose_for_computer(self, action, index=0, pause=0.35):
        """Open the menu of a computer and take one of its entries."""
        self.click_computer("more", index, pause=0.3)
        self.click_computer(action, index, pause=pause)

    def click_account(self, control, pause=0.35, **where):
        self.click_in_sheet(*account_point(control, width=self.size[0], **where), pause=pause)

    def add_by_code(self, pause=0.4):
        """Ask for the code that takes in a computer without a desktop."""
        x, y = empty_add_point(*self.size)
        self.click_point(x, y + self._lower() // 2, pause=0.1)
        self.wait_modal_open()
        self.save_native_screenshot("add-computer")
        self.click_point(*elsewhere_point(*self.size), pause=pause)

    def confirm_removal(self, pause=0.35):
        self.click_point(*removal_confirm_point(*self.size), pause=pause)

    def modal_scrim_is_clear(self):
        return is_hub_background(self.window_pixel(*modal_scrim_probe_point(*self.size)))

    def wait_modal_open(self, timeout=4):
        wait_for(lambda: not self.modal_scrim_is_clear(), timeout)

    def wait_modal_closed(self, timeout=5):
        wait_for(self.modal_scrim_is_clear, timeout)

    def copy_dialog_code(self):
        code = self.copy_code(lambda: self.xdo("key", "ctrl+c"), r"[\w-]{43}")
        self.xdo("key", "Escape")
        return code

    def copy_code(self, copy, pattern, timeout=4):
        """Copies until the clipboard holds a text like this, and returns its last group."""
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
            copy()
            r = sp.run(
                ["xclip", "-selection", "clipboard", "-out"],
                capture_output=True,
                timeout=2,
                env=env,
            )
            found = re.search(pattern, r.stdout.decode("utf-8", "ignore"))
            return found and found[found.re.groups]

        return wait_for(read_clipboard, timeout, interval=0.08)

    def _side_pixel(self, control):
        return self.window_pixel(*side_point(control, self.size[1]))

    def is_ready(self):
        """Whether the first page shows, with the logo beside it."""
        return is_yellow(self._side_pixel("logo"))

    def is_signed_in(self):
        """Whether the first page shows, with the letter of an account."""
        return self.is_ready() and is_account(self._side_pixel("avatar"))

    def is_shared(self):
        return is_on(self._side_pixel("share"))

    def is_controlled(self):
        return is_controlled(self._side_pixel("stop"))

    def click_side(self, control, pause=0.3):
        self.click_point(*side_point(control, self.size[1]), pause=pause)

    def _setting(self, control):
        """Open the page of a setting and tell where in it the setting is."""
        page, x, y = settings_point(control, self.size[0])
        self.open_page(page)
        return x, y + self._lower()

    def click_setting(self, control, pause=0.3):
        self.click_point(*self._setting(control), pause=pause)

    def setting_is_on(self, control):
        return is_on(self.window_pixel(*self._setting(control)))

    def add_this_computer(self, name, code=None, pause=0.6):
        """Add this machine to the account. Only members need a code from an owner."""
        self.click_setting("belongs")
        self.wait_modal_open()
        self.xdo("key", "ctrl+a")
        self.xdo("type", name)
        if code is not None:
            self.xdo("key", "Tab")
            self.xdo("type", "--delay", "3", "--", code)
        self.xdo("key", "Return")
        if pause > 0:
            time.sleep(pause)

    def leave_organization(self, pause=0.35):
        self.click_setting("belongs", pause=pause)
        self.wait_modal_open()

    def select_sharing_fps(self, fps=120, pause=0.3):
        self.click_setting(f"fps-{fps}", pause=pause)

    def own_number(self):
        """The number of this machine on the first page, by which others call it."""
        self.open_page("home")
        return self.copy_code(lambda: self.click_side("copy-number", pause=0.1), r"^\d{9}$")

    def random_password(self):
        """The digits in the text for callers, which exists while this machine is shared."""
        self.open_page("home")
        wait_for(lambda: self.is_shared() and not self.is_controlled(), 8)
        copy = lambda: self.click_side("copy-invitation", pause=0.1)
        return self.copy_code(copy, r"/#\d{9}\.(\d{8})\b")

    def choose_password(self, password, control="password"):
        """Switch the permanent password on for the first time, or change it later."""
        self.click_setting(control)
        self.wait_modal_open()
        self.xdo("type", password)
        self.xdo("key", "Return")

    def toggle_sharing(self, pause=0.5):
        self.open_page("home")
        self.click_side("stop" if self.is_controlled() else "share", pause=pause)

    def paste_address(self):
        """Put what was copied into the address bar."""
        self.open_page("home")
        self.click_in_sheet(*address_point(), pause=0.1)
        self.xdo("key", "ctrl+a", "ctrl+v")

    def dial(self, number, password=""):
        """Call another computer by its number, which asks for its password. A wrong one brings the
        question back."""
        self.open_page("home")
        self.click_in_sheet(*address_point(), pause=0.1)
        self.xdo("key", "ctrl+a")
        self.xdo("type", str(number))
        self.xdo("key", "Return")
        if password:
            self.wait_modal_open()
            self.retry_password(password)

    def retry_password(self, password):
        """Type a password where the dialog asks for it."""
        self.xdo("type", password)
        self.xdo("key", "Return")

    def find_aux_window(self, title, expected_size=None):
        return find_aux_window(title, expected_size=expected_size, display=self.display)

    def wait_aux_window(self, title, expected_size=None, timeout=5):
        return wait_for(lambda: self.find_aux_window(title, expected_size), timeout)

    def wait_aux_closed(self, title, timeout=4):
        wait_for(lambda: not self.find_aux_window(title), timeout)

    def stop_sharing_pill(self, screen_width, pause=0.0):
        sx, sy = sharing_pill_stop_point(screen_width)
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

    def _overlay(self):
        """What the places in the menu of a session depend on."""
        width, height = self.size
        return {"fab_pos": self.fab_pos, "width": width, "height": height, "screen": self.offers_screen}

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
        mx, my = session_menu_point(control, **self._overlay())
        if control in POPOVER_SIZES:
            self._popover_open = True
        elif control != "perf":
            self._popover_open = False
        if fullscreen:
            self.click_screen(mx, my, pause=pause)
        else:
            self.click_point(mx, my, pause=pause)

    def click_session_popover(self, control, pause=0.0):
        px, py = session_popover_point(control, **self._overlay())
        self._popover_open = False
        self.click_point(px, py, pause=pause)

    def choose_picture(self, setting, row, choices=3, pause=0.3):
        """Open the list of a setting in the open menu, and take the choice in that row of it."""
        self.click_session_menu(setting, pause=pause)
        x, y = picture_choice_point(setting, row, choices, **self._overlay())
        self.click_point(x, y, pause=pause)

    def toggle_perf_bar(self, pause=0.25):
        self.xdo("key", "ctrl+shift+m")
        if pause > 0:
            time.sleep(pause)

    def open_session_inbox(self, pause=0.4):
        self.toggle_session_menu(pause=0.2)
        self.click_session_menu("files", pause=pause)

    def download_inbox_row(self, row=0, files=1, pause=0.0):
        x, y = inbox_download_point(row, files, **self._overlay())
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
        ox, oy = self.origin or (0, 0)
        return is_dominant_channel(self.screen_pixel((ox + xy[0], oy + xy[1])), index)

    def wait_channel(self, index, timeout=10):
        wait_for(lambda: self.canvas_has_channel(index), timeout)

    def check_input(self, timeout=10, **click):
        """A click turns the test surface green, and a key turns it red."""
        self.click_canvas(**click)
        self.wait_channel(1, timeout)
        self.xdo("key", "x")
        self.wait_channel(0, timeout)

    def hub_is_visible(self):
        return is_hub_background(self.window_pixel(*hub_surface_probe_point(*self.size)))

    def release_outside_video(self):
        rx, ry = session_release_point(height=self.size[1])
        assert self.wid is not None, "release_outside_video requires X11 wid"
        self.xdo("mousemove", "--window", self.wid, rx, ry, "mouseup", 1)

    def fullscreen_top_is_video(self):
        r, _g, b = self.screen_pixel(FULLSCREEN_TOP_PROBE)
        return r < 100 and b > 170

    def menu_overlay_is_visible(self, fullscreen=False):
        mx, my = compute_overlay_layout(self.fab_pos, self.size)["menu"]
        probe = (mx + 3, my + 100)
        rgb = self.screen_pixel(probe) if fullscreen else self.window_pixel(*probe)
        return is_floating_surface(rgb)

    def popover_is_visible(self, popover):
        x, y = compute_overlay_layout(
            self.fab_pos, self.size, popover, screen=self.offers_screen
        )["popover"]
        return is_floating_surface(self.window_pixel(x + 3, y + 20))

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
    app_env = {
        "RAYDESK_SERVER": url,
        "HOME": str(work_dir),
        # The points to click count pixels, which some desktops scale.
        "GPUI_X11_SCALE_FACTOR": "1",
        **(env or {}),
    }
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
        drv.open_login()
        drv.save_native_screenshot("login")
        drv.login_keyboard(user=user, password=password)
        wait_for(drv.is_signed_in, 15)
        if connect:
            drv.wait_connect_ready()
        drv.save_native_screenshot("devices")
        if connect:
            drv.connect_first()
        yield drv

