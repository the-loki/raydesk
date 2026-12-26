"""Drive a Wayland-only GPUI controller through the nested compositor."""
from browser import ART, BIN, host, network, process, server, wait_for
from native import register
from contextlib import contextmanager
from io import BytesIO
from pathlib import Path
from PIL import Image
import os
import subprocess as sp
import sys
import tempfile
import time


@contextmanager
def x11_host(work, url):
    with process("Xvfb", ":91", "-screen", "0", "800x600x24", "-nolisten", "tcp"):
        wait_for(lambda: Path("/tmp/.X11-unix/X91").exists())
        wayland = os.environ.pop("WAYLAND_DISPLAY")
        os.environ.update(DISPLAY=":91", XDG_SESSION_TYPE="x11")
        with process(sys.executable, "tests/surface.py"), host(work, url, register(url)):
            del os.environ["DISPLAY"]
            os.environ.update(WAYLAND_DISPLAY=wayland, XDG_SESSION_TYPE="wayland")
            yield


def xdo(*args):
    return sp.check_output(["xdotool", *map(str, args)], text=True,
                           env={**os.environ, "DISPLAY": os.environ["OUTER_DISPLAY"]}).strip()


def screen():
    return Image.open(BytesIO(sp.check_output(["grim", "-t", "ppm", "-"])))


def pixel(index):
    rgb = screen().getpixel((352, 320))
    return rgb[index] > 150 and rgb[(index+1)%3] < 115 and rgb[(index+2)%3] < 115


def clipboard(work):
    text = "Wayland 主控输入".encode()
    sp.run(["wl-copy"], input=text, check=True)
    xdo("mousemove", 655, 28, "click", 1)
    def pasted():
        return text in sp.run(["xclip", "-display", ":91", "-selection", "clipboard", "-o"],
                              capture_output=True, timeout=2).stdout
    wait_for(pasted)
    reply = "远端正在回复".encode()
    sp.run(["xclip", "-display", ":91", "-selection", "clipboard", "-in"],
           input=reply, stdout=sp.DEVNULL, stderr=sp.DEVNULL, check=True)
    xdo("mousemove", 770, 28, "click", 1)
    wait_for(lambda: reply in sp.run(["wl-paste"], capture_output=True, timeout=2).stdout)
    png = BytesIO()
    Image.new("RGB", (50, 28), (168, 82, 43)).save(png, "PNG")
    sp.run(["wl-copy", "--type", "image/png"], input=png.getvalue(), check=True)
    xdo("mousemove", 655, 28, "click", 1)
    def same_image():
        reply = sp.run(["xclip", "-display", ":91", "-selection", "clipboard", "-t", "image/png", "-o"],
                       capture_output=True, timeout=2)
        return reply.stdout and Image.open(BytesIO(reply.stdout)).getpixel((4, 7))[:3] == (168, 82, 43)
    wait_for(same_image)
    item = work / "共享文件.txt"
    item.write_bytes(b"cross-desktop" * 2048)
    sp.run(["xclip", "-display", ":91", "-selection", "clipboard", "-t", "text/uri-list", "-in"],
           input=(item.as_uri()+"\r\n").encode(), stdout=sp.DEVNULL, stderr=sp.DEVNULL, check=True)
    xdo("mousemove", 770, 28, "click", 1)
    dest = work / "Raydesk" / item.name
    wait_for(lambda: dest.as_uri().encode() in sp.run(["wl-paste", "-t", "text/uri-list"],
                                                     capture_output=True, timeout=2).stdout)
    assert dest.read_bytes() == item.read_bytes()
    print("Wayland GPUI and X11 exchanged text, PNG and a file.")


def exercise(app, work):
    assert "DISPLAY" not in os.environ
    from Xlib.display import Display
    d = Display(os.environ["OUTER_DISPLAY"])
    wid = next(w.id for w in d.screen().root.query_tree().children if w.get_geometry().width == 1040)
    d.close()
    xdo("windowfocus", "--sync", wid)
    print(xdo("getwindowgeometry", wid))
    xdo("mousemove", 510, 370)
    time.sleep(3)
    assert app.poll() is None
    screen().save(ART / "wl-login.png")
    xdo("type", "alice")
    xdo("key", "Tab")
    xdo("type", "test-passphrase-long")
    xdo("key", "Return")
    time.sleep(1.2)
    screen().save(ART / "wl-home.png")
    xdo("key", "Return")
    wait_for(lambda: pixel(2), 12)
    xdo("mousemove", 520, 385, "click", 1)
    wait_for(lambda: pixel(1), 5)
    xdo("key", "x")
    wait_for(lambda: pixel(0), 5)
    screen().save(ART / "wl-control.png")
    clipboard(work)
    xdo("key", "ctrl+alt+Escape")
    wait_for(lambda: not pixel(0))
    print("GPUI native Wayland video, mouse, keyboard and disconnect passed.")


with tempfile.TemporaryDirectory() as tmp:
    work = Path(tmp)
    with network(work) as ice, server(work, ice) as url, x11_host(work, url), process(
        BIN / "raydesk", env={"RAYDESK_SERVER": url, "HOME": str(work), "RAYDESK_RENDER_LOG": "1"}
    ) as app:
        try:
            exercise(app, work)
        except Exception:
            screen().save(ART / "wl-failure.png")
            raise
