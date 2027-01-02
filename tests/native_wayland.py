"""Drive a Wayland-only GPUI controller through the nested compositor."""
from contextlib import contextmanager
from io import BytesIO
from pathlib import Path
from PIL import Image
import os
import subprocess as sp
import sys
import tempfile
import time

from gpui_driver import GpuiDriver
from gpui_geometry import LAUNCHER_SIZE
from gpui_probes import check_bar, check_pointer, is_yellow
from harness import (
    ART,
    BIN,
    host,
    network,
    process,
    register_host_code,
    remote_screen,
    server,
    wait_for,
    x11_display,
)

desktop = os.environ["XDG_CURRENT_DESKTOP"]
# Sway gives the window the whole screen, the others put it in the middle.
WAYLAND_VIEWER_SIZE = (1040, 712) if desktop == "sway" else LAUNCHER_SIZE
ORIGIN = {"GNOME": (280, 210), "KDE": (280, 194)}.get(desktop)
# Below the top bar or the title, once the window was maximized for a session.
MAXIMIZED = {"GNOME": ((0, 32), (1200, 788)), "KDE": ((0, 36), (1200, 784))}.get(
    desktop, (ORIGIN, WAYLAND_VIEWER_SIZE)
)
prefix = "wl" if desktop == "sway" else desktop.lower() + "-viewer"


@contextmanager
def x11_host(work, url):
    with x11_display(":91", "800x600x24"):
        wayland, xwayland = os.environ.pop("WAYLAND_DISPLAY"), os.environ.get("DISPLAY")
        os.environ.update(DISPLAY=":91", XDG_SESSION_TYPE="x11")
        with process(
            sys.executable,
            "tests/surface.py",
            env={"TEST_PASTED": str(work / "pasted")},
        ), host(work, url, register_host_code(url)):
            del os.environ["DISPLAY"]
            if xwayland:
                os.environ["DISPLAY"] = xwayland
            os.environ.update(WAYLAND_DISPLAY=wayland, XDG_SESSION_TYPE="wayland")
            yield


def clipboard(drv, work):
    import numpy as np

    def red_area():
        image = np.asarray(drv.capture())[:, :, :3]
        return int(((image[:, :, 0] > 170) & (image[:, :, 1] < 90) & (image[:, :, 2] < 90)).sum())

    original = red_area()
    drv.open_session_inbox(pause=0.2)
    wait_for(lambda: original * 0.45 < red_area() < original * 0.94)
    drv.close_session_menu(pause=0.1)
    wait_for(lambda: red_area() > 0.96 * original)
    drv.check_input()
    print("The video followed the floating menu and accepted mouse and keyboard input again.")

    text = "Wayland 主控输入".encode()
    sp.run(["wl-copy", "--type", "text/plain;charset=utf-8"], input=text, check=True, timeout=4)
    wait_for(lambda: text in sp.run(["wl-paste"], capture_output=True, timeout=2).stdout)
    drv.push_clipboard()

    def pasted():
        return (
            text
            in sp.run(
                ["xclip", "-display", ":91", "-selection", "clipboard", "-o"],
                capture_output=True,
                timeout=2,
            ).stdout
        )

    wait_for(pasted)
    drv.xdo("key", "ctrl+v")
    wait_for(lambda: (work / "pasted").exists() and (work / "pasted").read_bytes() == text, 5)
    print("Native paste shortcut reached the remote app.")

    reply = "远端正在回复".encode()
    sp.run(
        ["xclip", "-display", ":91", "-selection", "clipboard", "-in"],
        input=reply,
        stdout=sp.DEVNULL,
        stderr=sp.DEVNULL,
        check=True,
    )
    # It arrives by itself.
    wait_for(lambda: reply in sp.run(["wl-paste"], capture_output=True, timeout=2).stdout)

    png = BytesIO()
    Image.new("RGB", (50, 28), (168, 82, 43)).save(png, "PNG")
    sp.run(["wl-copy", "--type", "image/png"], input=png.getvalue(), check=True)
    drv.push_clipboard()

    def same_image():
        out = sp.run(
            ["xclip", "-display", ":91", "-selection", "clipboard", "-t", "image/png", "-o"],
            capture_output=True,
            timeout=2,
        )
        return out.stdout and Image.open(BytesIO(out.stdout)).getpixel((4, 7))[:3] == (168, 82, 43)

    wait_for(same_image)
    png = BytesIO()
    Image.new("RGB", (28, 50), (43, 168, 82)).save(png, "PNG")
    sp.run(
        ["xclip", "-display", ":91", "-selection", "clipboard", "-t", "image/png", "-in"],
        input=png.getvalue(),
        stdout=sp.DEVNULL,
        stderr=sp.DEVNULL,
        check=True,
    )

    def local_png():
        data = sp.run(["wl-paste", "-t", "image/png"], capture_output=True, timeout=2).stdout
        return data and Image.open(BytesIO(data)).getpixel((4, 7))[:3] == (43, 168, 82)

    wait_for(local_png)
    local = work / "发送到 X11.txt"
    local.write_bytes(b"from-wayland" * 5000)
    sp.run(
        ["wl-copy", "--type", "text/uri-list"],
        input=(local.as_uri() + "\r\n").encode(),
        check=True,
    )
    drv.push_clipboard()
    dest = work / "inbox" / local.name
    wait_for(dest.exists)
    assert dest.read_bytes() == local.read_bytes()

    item = work / "共享文件.txt"
    item.write_bytes(b"cross-desktop" * 2048)
    sp.run(
        ["xclip", "-display", ":91", "-selection", "clipboard", "-t", "text/uri-list", "-in"],
        input=(item.as_uri() + "\r\n").encode(),
        stdout=sp.DEVNULL,
        stderr=sp.DEVNULL,
        check=True,
    )
    drv.pull_clipboard()
    dest = work / "Raydesk" / item.name
    wait_for(
        lambda: dest.as_uri().encode()
        in sp.run(["wl-paste", "-t", "text/uri-list"], capture_output=True, timeout=2).stdout
    )
    assert dest.read_bytes() == item.read_bytes()
    print("Wayland GPUI and X11 exchanged text, PNG and a file.")


def connect(drv, channel):
    """Ends when the floating logo and the picture have the whole window."""
    drv.connect_first()
    drv.origin, drv.size = MAXIMIZED
    wait_for(lambda: is_yellow(drv.window_pixel(15, 27)) and drv.canvas_has_channel(channel), 12)


def captured_mouse(drv, work):
    """A program that hides the pointer gets movements instead of places until it shows it again."""
    def is_at(x, y):
        now = remote_screen(":91")[1]
        return abs(now[0] - x) <= 2 and abs(now[1] - y) <= 2

    drv.click_canvas(0.25, 0.25, source_size=(800, 600))
    wait_for(lambda: is_at(200, 150), 3)
    drv.xdo("key", "h")
    time.sleep(1)
    # The picture is larger here than the screen there, which places would tell.
    drv.xdo("mousemove_relative", "--", 200, -20)
    if desktop == "sway":
        wait_for(lambda: is_at(400, 130), 3)
        # The pointer is held over the logo now, which must not take the clicks.
        drv.xdo("key", "ctrl+shift+o")
        time.sleep(0.5)
        drv.toggle_session_menu(pause=1)
        log = work / "buttons"
        log.write_text("")
        drv.xdo("click", 1)
        wait_for(lambda: len(log.read_text().splitlines()) == 2, 3)
        assert is_at(400, 130), remote_screen(":91")
    else:
        # A nested KWin locks the pointer, but does not tell how far the mouse moves.
        time.sleep(0.5)
        assert is_at(200, 150), remote_screen(":91")
    drv.capture(ART / f"{prefix}-captured-mouse.png")
    drv.xdo("key", "Escape")
    time.sleep(1)
    drv.click_canvas()
    wait_for(lambda: is_at(400, 300), 3)
    print("The mouse was captured while the program there had hidden the pointer.")


def exercise(app, drv, work):
    assert desktop == "GNOME" or "DISPLAY" not in os.environ
    wid = drv.wait_main_window(compositor_min_width=LAUNCHER_SIZE[0])
    print(drv.xdo("getwindowgeometry", wid))
    drv.move_point(*drv.canvas_point())
    if desktop == "GNOME":
        time.sleep(1.4)
        drv.xdo("key", "Escape")
    time.sleep(3)
    assert app.poll() is None
    # Some nested shells swallow the first click into a window.
    drv.click_point(320, 360, pause=0.5)
    drv.open_page("account", pause=1)
    drv.capture(ART / f"{prefix}-login.png")
    drv.login_keyboard()
    wait_for(drv.is_signed_in, 15)
    drv.wait_connect_ready()
    drv.capture(ART / f"{prefix}-home.png")
    connect(drv, 2)
    if directory := os.getenv("FRAMEBUFFER"):
        check_pointer(drv, directory)
    drv.check_input(5)
    # A nested GNOME cannot do it at all.
    if desktop != "GNOME":
        captured_mouse(drv, work)
        drv.xdo("key", "x")
        drv.wait_channel(0)

    def buffers():
        return Path(f"/proc/{app.pid}/maps").read_text().count("/memfd:raydesk-video")

    if os.getenv("EXPECT_WAYLAND_SHM"):
        # A notice covers the picture for a while.
        wait_for(lambda: buffers() == 3, 8)
    drv.drag_session_fab(340, 120, pause=0.25)
    assert drv.canvas_has_channel(0), "Dragging floating logo leaked click to remote host"
    if os.getenv("EXPECT_WAYLAND_SHM"):
        wait_for(lambda: buffers() == 3, 4)
    drv.drag_session_fab(12, 12, pause=0.25)
    assert drv.canvas_has_channel(0), "Returning floating logo leaked click to remote host"
    if os.getenv("EXPECT_WAYLAND_SHM"):
        wait_for(lambda: buffers() == 3, 4)
    if os.getenv("EXPECT_WAYLAND_SHM"):
        check_bar(drv, lambda: buffers() == 3)
    drv.capture(ART / f"{prefix}-control.png")
    clipboard(drv, work)
    cycles = int(os.getenv("CYCLES", "3"))
    for n in range(cycles):
        if n:
            connect(drv, 0)
            drv.check_input()
        drv.disconnect_shortcut(desktop=desktop)
        drv.origin, drv.size = ORIGIN, WAYLAND_VIEWER_SIZE
        wait_for(drv.hub_is_visible, 3)
        try:
            wait_for(lambda: buffers() == 0, 3)
        except TimeoutError:
            raise AssertionError(
                f"{buffers()} video mappings still present after session {n + 1}"
            ) from None
    print(f"Clean video teardown after {cycles} sessions.")
    print("GPUI native Wayland video, mouse, keyboard and disconnect passed.")


with tempfile.TemporaryDirectory() as tmp:
    work = Path(tmp)
    log = work / "viewer.log"
    drv = GpuiDriver(
        display=os.environ["OUTER_DISPLAY"],
        origin=ORIGIN,
        size=WAYLAND_VIEWER_SIZE,
        wayland_env=os.environ if desktop == "sway" else None,
        use_grim=(desktop == "sway"),
    )
    with network() as ice, server(work, ice) as url, x11_host(work, url), log.open(
        "w"
    ) as errors, process(
        BIN / "raydesk",
        env={"RAYDESK_SERVER": url, "HOME": str(work), "RAYDESK_RENDER_LOG": "1"},
        stderr=errors,
    ) as app:
        try:
            exercise(app, drv, work)
            if os.getenv("EXPECT_WAYLAND_SHM"):
                trace = log.read_text()
                assert (
                    "Wayland shared video" in trace and "Wayland direct decode" in trace
                ), "Missing native video"
        except Exception:
            drv.capture(ART / f"{prefix}-failure.png")
            raise
        finally:
            print(log.read_text())
