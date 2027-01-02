"""Two independent X servers for a real GPUI controller and host."""
from contextlib import contextmanager
from io import BytesIO
from pathlib import Path
import json
import os
import re
import signal
import subprocess as sp
import sys
import tempfile
import time

from gpui_driver import GpuiDriver, close_window, launch_gpui
from gpui_geometry import LAUNCHER_SIZE, direct_surface_bounds
from gpui_probes import check_bar, check_pointer
from harness import (
    AccountClient,
    BIN,
    add_resolution,
    check_drag,
    check_wheel,
    host,
    network,
    process,
    random_password,
    register_host_code,
    remote_screen,
    server,
    wait_for,
    x11_display,
)

HOST_SOURCE_SIZE = (800, 600)
FULLSCREEN_MONITOR_SIZE = (1152, 800)


def check_remote_pointer(x, y):
    at = remote_screen(":91")[1]
    assert at == (x, y), at


def clipboard(drv, work, endpoint):
    controller = os.environ["DISPLAY"]

    def put(display_name, fmt, data):
        sp.run(
            ["xclip", "-display", display_name, "-selection", "clipboard", "-in", "-target", fmt],
            input=data,
            stdout=sp.DEVNULL,
            stderr=sp.DEVNULL,
            check=True,
        )

    def has(display_name, fmt, content):
        return (
            content
            in sp.run(
                ["xclip", "-display", display_name, "-selection", "clipboard", "-out", "-target", fmt],
                stdout=sp.PIPE,
                stderr=sp.DEVNULL,
                timeout=2,
            ).stdout
        )

    text = "桌面端发往被控端".encode()
    put(controller, "UTF8_STRING", text)
    drv.push_clipboard()
    wait_for(lambda: has(":91", "UTF8_STRING", text))
    pasted = work / "pasted"
    local = "Ctrl+V 等待远端确认".encode()
    put(controller, "UTF8_STRING", local)
    drv.xdo("key", "ctrl+v")
    wait_for(pasted.exists, 4)
    assert pasted.read_bytes() == local, pasted.read_bytes()
    pasted.unlink()
    for shortcut in ("ctrl+c", "ctrl+x"):
        drv.xdo("key", shortcut)
        wait_for(lambda: has(":91", "UTF8_STRING", b"remote selection"))
        drv.xdo("key", "ctrl+v")
        wait_for(pasted.exists, 4)
        assert pasted.read_bytes() == b"remote selection", pasted.read_bytes()
        pasted.unlink()
        wait_for(lambda: has(controller, "UTF8_STRING", b"remote selection"))
        drv.xdo("windowfocus", "1")
        put(controller, "UTF8_STRING", local)
        time.sleep(0.1)
        drv.xdo("windowfocus", "--sync", drv.wid, "key", "ctrl+v")
        wait_for(pasted.exists, 4)
        assert pasted.read_bytes() == local
        pasted.unlink()
    item = work / "切换焦点.dat"
    item.write_bytes(b"ignore-delayed-paste" * 60000)
    put(controller, "text/uri-list", (item.as_uri() + "\r\n").encode())
    # The release build can send the file before xdotool changes focus.
    # Delay the receiving process so the acknowledgement always comes last.
    endpoint.send_signal(signal.SIGSTOP)
    try:
        drv.xdo("key", "ctrl+v", "windowfocus", "1")
        time.sleep(0.1)
        drv.xdo("windowfocus", "--sync", drv.wid)
        assert not (work / "inbox" / item.name).exists()
    finally:
        endpoint.send_signal(signal.SIGCONT)
    wait_for(lambda: (work / "inbox" / item.name).exists(), 10)
    wait_for(lambda: has(":91", "text/uri-list", b"inbox/"))
    time.sleep(0.2)
    assert not pasted.exists()
    (work / "inbox" / item.name).unlink()
    print("GPUI Ctrl+V updated the remote app and canceled a delayed paste after focus changed.")
    from PIL import Image

    png = BytesIO()
    Image.new("RGB", (43, 27), (220, 55, 118)).save(png, "PNG")
    put(":91", "image/png", png.getvalue())
    drv.pull_clipboard()
    wait_for(lambda: has(controller, "image/png", b"PNG"))
    image = sp.check_output(["xclip", "-selection", "clipboard", "-out", "-target", "image/png"])
    assert Image.open(BytesIO(image)).getpixel((15, 8))[:3] == (220, 55, 118)
    paths = [work / "localA.txt", work / "localB.txt"]
    for n, f in enumerate(paths):
        f.write_bytes(bytes(range(256)) * (700 + n))
    put(controller, "text/uri-list", ("\r\n".join(f.as_uri() for f in paths) + "\r\n").encode())
    drv.push_clipboard()
    wait_for(lambda: has(":91", "text/uri-list", b"/inbox/localB.txt"))
    for f in paths:
        assert (work / "inbox" / f.name).read_bytes() == f.read_bytes()
    print("Native text, PNG and batch clipboard between isolated desktops passed.")
    drv.open_session_inbox(pause=0.5)
    drv.save_native_screenshot("files")
    drv.download_inbox_row(0, files=len(list((work / "inbox").iterdir())))
    downloaded = wait_for(lambda: next((work / "Raydesk").glob("*.txt"), None))
    assert downloaded.read_bytes() == (work / "inbox" / downloaded.name).read_bytes()
    drv.close_session_menu(pause=0.2)


def resize_video(drv, work):
    from Xlib.display import Display
    from Xlib.error import BadDrawable

    display = Display()
    window = display.create_resource_object("window", int(drv.wid))

    def direct(bounds=None):
        expected = bounds or direct_surface_bounds(*drv.size, source_size=HOST_SOURCE_SIZE)
        for child in window.query_tree().children:
            try:
                g = child.get_geometry()
            except BadDrawable:
                continue  # The old surface can disappear between these X11 replies.
            if (g.x, g.y, g.width, g.height) == expected:
                return child
        return False

    drv.resize_window(*HOST_SOURCE_SIZE)
    if os.getenv("EXPECT_XSHM"):
        wait_for(direct, 5)
    drv.click_canvas()
    drv.wait_channel(1)
    check_remote_pointer(400, 300)
    (work / "buttons").write_text("")
    drv.drag_canvas(0.25, 0.5, 0.5, 0.5, 0.75, 0.5)
    check_drag(work, ":91")
    (work / "buttons").write_text("")
    sp.run(
        ["xdotool", "mousemove", "120", "120"],
        env={**os.environ, "DISPLAY": ":91"},
        check=True,
    )
    drv.xdo("click", 5)
    check_wheel(work, 600, ":91")
    drv.xdo("key", "x")
    drv.wait_channel(0)
    if os.getenv("EXPECT_XSHM"):
        sp.run(
            ["xclip", "-selection", "clipboard", "-in"],
            input=b"keep-video-live",
            stdout=sp.DEVNULL,
            stderr=sp.DEVNULL,
            check=True,
        )
        drv.xdo("key", "ctrl+v")
        pasted = work / "pasted"
        wait_for(lambda: pasted.exists() and pasted.read_bytes() == b"keep-video-live", 5)
        pasted.unlink()
        time.sleep(0.3)
        child = direct()
        assert child, "Clipboard status obscured the unscaled X11 video"
        child.clear_area(0, 0, 0, 0)
        display.sync()
        assert drv.canvas_has_channel(0), "Expose lost the last shared image"
        backend = os.getenv("EXPECT_XSHM")
        if backend in ("image", "pixmap"):
            assert f"X11 shared {backend} 800x600" in (work / "viewer.log").read_text(), backend
        if os.getenv("EXPECT_DIRECT_DECODE"):
            assert (
                "X11 direct decode 800x600" in (work / "viewer.log").read_text()
            ), "No direct decode to shared pixels"
        print("Clipboard completion and expose kept shared video active.")
    # Free-form arbitrary FAB drag must not leak pointer clicks to the remote host
    # and must keep X11 zero-copy video active with dynamically updated cutout.
    drv.drag_session_fab(420, 140, pause=0.25)
    assert drv.canvas_has_channel(0), "Dragging floating logo leaked click to remote host"
    if os.getenv("EXPECT_XSHM"):
        wait_for(direct, 4)
    drv.drag_session_fab(12, 12, pause=0.25)
    assert drv.canvas_has_channel(0), "Returning floating logo leaked click to remote host"
    if os.getenv("EXPECT_XSHM"):
        wait_for(direct, 4)
    print("Free-form floating logo drag preserved zero-copy X11 cutout with zero click leak.")
    if os.getenv("EXPECT_XSHM"):
        check_bar(drv, direct)
    drv.resize_window(800, 592)
    if os.getenv("EXPECT_XSHM"):
        wait_for(direct, 5)
    drv.check_input()
    check_remote_pointer(400, 300)
    if os.getenv("EXPECT_DIRECT_DECODE"):
        wait_for(lambda: "X11 direct decode 789x592" in (work / "viewer.log").read_text(), 4)
    print("Downscaled video with odd pixel width preserved pointer alignment.")
    if os.getenv("EXPECT_XSHM"):
        drv.resize_window(1600, 1200)
        wait_for(direct, 4)
        drv.check_input()
        check_remote_pointer(400, 300)
        print("A half-resolution image stayed on the shared surface with correct input.")
    drv.resize_window(1040, 712)
    wait_for(lambda: not window.query_tree().children)
    drv.click_canvas()
    drv.wait_channel(1)
    drv.resize_window(*LAUNCHER_SIZE)
    time.sleep(0.25)
    display.close()
    print("Native 1:1 and scaled views kept pointer alignment and live updates.")


def picture_settings(drv, work):
    """Each choice takes effect at once, on the host or in this window, and is remembered."""
    saved = lambda: json.loads((work / ".config/raydesk/settings.json").read_text())["picture"]

    def points_to(x, y, wanted):
        drv.move_point(x, y)
        wait_for(lambda: max(abs(a - b) for a, b in zip(remote_screen(":91")[1], wanted)) <= 2, 4)

    def choose(setting, row):
        drv.toggle_session_menu()
        drv.choose_picture(setting, row)
        drv.close_session_menu()

    drv.resize_window(900, 400)
    choose("fit", 1)
    wait_for(lambda: saved()["fit"] == "stretch")
    points_to(225, 300, (200, 450))
    drv.save_native_screenshot("stretched")

    drv.resize_window(*HOST_SOURCE_SIZE)
    choose("fit", 2)
    wait_for(lambda: saved()["fit"] == "original")
    drv.resize_window(600, 440)
    points_to(300, 220, (400, 300))
    points_to(599, 439, (799, 599))
    drv.save_native_screenshot("original-size")
    drv.resize_window(1000, 700)
    points_to(500, 350, (400, 300))
    points_to(100, 50, (0, 0))

    drv.resize_window(*HOST_SOURCE_SIZE)
    drv.toggle_perf_bar()
    drv.toggle_session_menu()
    drv.choose_picture("fit", 0)
    drv.choose_picture("fps", 2)
    drv.choose_picture("mbps", 2, choices=4)
    assert saved() == {"fit": "contain", "mouse": "auto", "fps": 120, "mbps": 30, "lines": None, "muted": False}, saved()
    drv.click_session_menu("screen")
    time.sleep(1.2)
    drv.save_native_screenshot("picture-settings")
    drv.close_session_menu()
    drv.toggle_perf_bar()
    points_to(400, 300, (400, 300))
    print("The picture settings changed the display and the host, and are remembered.")


def change_remote_screen(drv):
    """The other screen changes for the session, in which the pointer still meets its target."""
    drv.toggle_session_menu()
    drv.choose_picture("screen", 2)
    wait_for(lambda: remote_screen(":91")[0] == HOST_SOURCE_SIZE, 8)
    drv.save_native_screenshot("other-resolution")
    drv.close_session_menu()

    def follows():
        drv.move_point(*drv.canvas_point(0.25, 0.5, source_size=HOST_SOURCE_SIZE))
        x, y = remote_screen(":91")[1]
        return abs(x - 200) <= 2 and abs(y - 300) <= 2

    wait_for(follows, 5)


def app(work, url, endpoint):
    with launch_gpui(work, url) as drv:
        try:
            drv.wait_channel(2, 15)
        except Exception:
            drv.save_native_screenshot("error")
            raise
        drv.save_native_screenshot("control")
        if directory := os.getenv("FRAMEBUFFER"):
            check_pointer(drv, directory)
        drv.check_input()
        resize_video(drv, work)
        clipboard(drv, work, endpoint)
        drv.resize_window(904, 664)
        time.sleep(0.4)
        drv.click_canvas()
        drv.wait_channel(1)
        check_remote_pointer(400, 300)
        from Xlib.display import Display

        d = Display(":91")

        def dragging():
            return d.screen().root.query_pointer().mask & 256

        drv.xdo("mousedown", 1)
        wait_for(dragging)
        drv.release_outside_video()
        wait_for(lambda: not dragging(), 2)
        d.close()
        drv.xdo("keydown", "a")

        def pressed():
            from Xlib.display import Display

            d = Display(":91")
            keymap = d.query_keymap()
            d.close()
            return keymap[4] & 64

        wait_for(pressed)
        drv.xdo("windowfocus", "1")
        wait_for(lambda: not pressed())
        drv.xdo("keyup", "a")
        drv.xdo("windowfocus", "--sync", drv.wid)
        picture_settings(drv, work)
        captured_mouse(drv, work)
        drv.disconnect_shortcut()
        wait_for(drv.hub_is_visible)
        print("GPUI login, saved device, remote video, click, key and disconnect passed.")


def captured_mouse(drv, work):
    """A program that hides the pointer gets movements instead of places until it shows it again."""
    log = work / "buttons"
    pointer = lambda screen: remote_screen(screen)[1]
    at = drv.window_geometry()
    middle = at["X"] + at["WIDTH"] // 2, at["Y"] + at["HEIGHT"] // 2

    def is_held():
        return all(abs(at - to) <= 10 for at, to in zip(pointer(None), middle))

    drv.click_canvas(0.25, 0.25)
    wait_for(lambda: pointer(":91") == (200, 150), 2)
    before = pointer(None)
    drv.xdo("key", "h")
    wait_for(is_held, 3)
    drv.save_native_screenshot("captured-mouse")
    log.write_text("")
    for _ in range(4):
        drv.xdo("mousemove_relative", "--", 100, -10)
    wait_for(lambda: pointer(":91") == (600, 110), 2)
    assert is_held(), "The mouse left the middle of the window"
    drv.xdo("click", 1)
    wait_for(lambda: len(log.read_text().splitlines()) == 2, 2)
    assert log.read_text().splitlines()[0] == "ButtonPress 600 110", log.read_text()

    # The menu frees it for as long as it is open.
    drv.xdo("key", "ctrl+shift+o")
    wait_for(lambda: pointer(None) == before, 2)
    drv.xdo("mousemove_relative", "--", 0, 120)
    time.sleep(0.3)
    assert pointer(":91") == (600, 110), "The way to the menu moved the pointer there"
    drv.xdo("key", "ctrl+shift+o")
    wait_for(is_held, 3)

    drv.xdo("key", "Escape")
    time.sleep(0.5)
    drv.click_canvas(0.25, 0.25)
    wait_for(lambda: pointer(":91") == (200, 150), 2)
    print("The mouse was captured while the program there had hidden the pointer.")


@contextmanager
def window_manager():
    """Yield once openbox owns the root window: map requests sent during its startup are lost."""
    with process("openbox", "--sm-disable"):
        wait_for(
            lambda: "window id" in sp.check_output(["xprop", "-root", "_NET_SUPPORTING_WM_CHECK"], text=True)
        )
        yield


def window_size(drv):
    lines = drv.xdo("getwindowgeometry", "--shell", drv.wid).split()
    values = dict(line.split("=") for line in lines)
    return int(values["WIDTH"]), int(values["HEIGHT"])


def maximize(drv):
    """Ask the window manager for it, as a click on the title does."""
    from Xlib import X, display
    from Xlib.protocol.event import ClientMessage

    d = display.Display()
    state, *sides = (
        d.intern_atom(f"_NET_WM_STATE{side}") for side in ("", "_MAXIMIZED_VERT", "_MAXIMIZED_HORZ")
    )
    window = d.create_resource_object("window", int(drv.wid))
    event = ClientMessage(window=window, client_type=state, data=(32, [1, *sides, 1, 0]))
    d.screen().root.send_event(event, X.SubstructureRedirectMask | X.SubstructureNotifyMask)
    d.sync()
    d.close()


def wait_maximized(drv):
    """The window takes the room of the screen, below its title, as soon as the picture is there."""
    screen_w, screen_h = FULLSCREEN_MONITOR_SIZE
    wait_for(lambda: window_size(drv)[0] > LAUNCHER_SIZE[0], 4)
    time.sleep(0.3)
    drv.size = width, height = window_size(drv)
    assert screen_w - 8 <= width <= screen_w and screen_h - 48 < height < screen_h, drv.size
    return drv.size


def fullscreen(work, url):
    screen_w, screen_h = FULLSCREEN_MONITOR_SIZE
    with window_manager(), launch_gpui(work, url) as drv:
        drv.wait_channel(2, 15)

        def wait_window_size(size):
            wait_for(lambda: window_size(drv) == size, 4)

        maximized = wait_maximized(drv)
        drv.toggle_fullscreen()
        try:
            wait_window_size(FULLSCREEN_MONITOR_SIZE)
            drv.size = FULLSCREEN_MONITOR_SIZE
            wait_for(drv.fullscreen_top_is_video, 5)
            drv.click_canvas(fullscreen=True)
            drv.wait_channel(1)
            check_remote_pointer(screen_w // 2, screen_h // 2)
            drv.toggle_session_menu(fullscreen=True, pause=0.35)
            wait_for(lambda: drv.menu_overlay_is_visible(fullscreen=True), 5)
            drv.save_native_screenshot("overlay")
            drv.click_session_menu("fullscreen", fullscreen=True)
            wait_window_size(maximized)
            drv.size = maximized
            time.sleep(0.4)
            drv.toggle_fullscreen()
            wait_window_size(FULLSCREEN_MONITOR_SIZE)
            drv.size = FULLSCREEN_MONITOR_SIZE
            time.sleep(0.4)
            change_remote_screen(drv)
            drv.disconnect_shortcut()
            wait_window_size(LAUNCHER_SIZE)
            wait_for(lambda: remote_screen(":91")[0] == FULLSCREEN_MONITOR_SIZE, 5)

            # The setting holds in a window that was maximized before, too.
            drv.size = LAUNCHER_SIZE
            time.sleep(0.4)
            drv.click_setting("fullscreen")
            maximize(drv)
            wait_window_size(maximized)
            drv.size = maximized
            time.sleep(0.4)
            drv.open_page("home")
            drv.connect_first()
            wait_window_size(FULLSCREEN_MONITOR_SIZE)
            drv.disconnect_shortcut()
            wait_window_size(maximized)
        except Exception:
            drv.save_native_screenshot("fullscreen-error")
            raise
    print("Full screen GPUI video filled the monitor with a recoverable overlay toolbar.")


def stopped(work, url, endpoint):
    """The screen gets its resolution back when the program there is stopped during a session."""
    home = work / "again"
    home.mkdir()
    with window_manager(), launch_gpui(home, url) as drv:
        drv.wait_channel(1, 15)
        wait_maximized(drv)
        change_remote_screen(drv)
        endpoint.terminate()
        assert endpoint.wait(5) == 0
        assert remote_screen(":91")[0] == FULLSCREEN_MONITOR_SIZE
    print("The program on the other computer stopped and gave its screen the resolution back.")


def other_account(work, url, log):
    """A caller from another account types the password of the machine before the session."""
    member = AccountClient.register(url, "bobby")
    member.join_org(AccountClient.login(url).issue_invite())
    home = work / "bobby"
    home.mkdir()
    with launch_gpui(home, url, user="bobby") as drv:
        time.sleep(0.4)
        drv.save_native_screenshot("other-account")
        drv.retry_password("00000000")
        time.sleep(1.5)
        drv.save_native_screenshot("other-account-refused")
        assert not drv.canvas_has_channel(1), "A wrong password opened the machine"
        drv.retry_password(random_password(log))
        drv.wait_channel(1, 15)
        drv.disconnect_shortcut()
    print("Another account entered with the password of the machine only.")


def check_identity(drv):
    """Desktops find the name and the icon of a window by its class, or else in the window."""
    told = sp.check_output(["xprop", "-id", drv.wid, "WM_CLASS", "_NET_WM_ICON"], text=True)
    classes = re.search(r"WM_CLASS\(STRING\) = (.*)", told)[1]
    name = classes.split('"')[-2]
    assert Path("deploy", f"{name}.desktop").exists(), f"No desktop file belongs to {classes}"
    assert "Icon (128 x 128)" in told, told[:200]
    print("The window tells its name and its icon.")


def without_account(work, url, log):
    """Someone types the number and the password of the machine, and only clicks it the next time."""
    number = json.loads((work / "machine.json").read_text())["enrollment"]["id"]
    home = work / "stranger"
    home.mkdir()
    env = {"RAYDESK_SERVER": url, "HOME": str(home), "XDG_CONFIG_HOME": str(home / ".config")}
    with process(BIN / "raydesk", env=env) as app:
        drv = GpuiDriver()
        drv.wait_main_window(app)
        check_identity(drv)
        wait_for(drv.is_ready, 15)
        drv.dial(number, "00000000")
        time.sleep(1.5)
        drv.save_native_screenshot("dial-refused")
        assert not drv.canvas_has_channel(1), "A wrong password opened the machine"
        drv.retry_password(random_password(log))
        drv.wait_channel(1, 15)
        drv.disconnect_shortcut()
        wait_for(lambda: drv.hub_is_visible(), 5)
    with process(BIN / "raydesk", env=env) as app:
        drv = GpuiDriver()
        drv.wait_main_window(app)
        wait_for(drv.is_ready, 15)
        time.sleep(1)
        drv.save_native_screenshot("recent")
        drv.connect_first()
        drv.wait_channel(1, 15)
        drv.disconnect_shortcut()
        wait_for(lambda: drv.hub_is_visible(), 5)
        time.sleep(0.4)
        drv.save_native_screenshot("recent-again")
        drv.connect_first()
        drv.wait_channel(1, 15)
        close_window(drv.wid)
        assert app.wait(5) == 0, "Closing the window during a session was no clean end"
    print("Without an account, the number and the password opened the machine, and then one click did.")


def main():
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        with network() as ice, server(work, ice) as url:
            code = register_host_code(url)
            os.environ["XDG_RUNTIME_DIR"] = tmp
            full = "--fullscreen" in sys.argv
            w, h = FULLSCREEN_MONITOR_SIZE if full else HOST_SOURCE_SIZE
            with x11_display(":91", f"{w}x{h}x24"):
                if full:
                    add_resolution(*HOST_SOURCE_SIZE, ":91")
                with process(
                    sys.executable,
                    "tests/surface.py",
                    env={"DISPLAY": ":91", "TEST_PASTED": str(work / "pasted")},
                ):
                    log = work / "host.log"
                    with log.open("w") as out, host(
                        work, url, code, log=out, env={"DISPLAY": ":91"}
                    ) as endpoint:
                        if full:
                            fullscreen(work, url)
                            other_account(work, url, log)
                            without_account(work, url, log)
                            stopped(work, url, endpoint)
                        else:
                            app(work, url, endpoint)


if __name__ == "__main__":
    main()
