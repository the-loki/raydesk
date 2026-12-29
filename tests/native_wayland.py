"""Drive a Wayland-only GPUI controller through the nested compositor."""
from browser import ART, BIN, host, network, process, server, wait_for
from native import register
from contextlib import contextmanager
from io import BytesIO
from pathlib import Path
from PIL import Image, ImageGrab
import os
import subprocess as sp
import sys
import tempfile
import time


desktop = os.environ["XDG_CURRENT_DESKTOP"]
prefix = "wl" if desktop == "sway" else desktop.lower()+"-viewer"

@contextmanager
def x11_host(work, url):
    with process("Xvfb", ":91", "-screen", "0", "800x600x24", "-nolisten", "tcp"):
        wait_for(lambda: Path("/tmp/.X11-unix/X91").exists())
        wayland = os.environ.pop("WAYLAND_DISPLAY")
        os.environ.update(DISPLAY=":91", XDG_SESSION_TYPE="x11")
        with process(sys.executable, "tests/surface.py",env={"TEST_PASTED": str(work/"pasted")}), host(work, url, register(url)):
            del os.environ["DISPLAY"]
            os.environ.update(WAYLAND_DISPLAY=wayland, XDG_SESSION_TYPE="wayland")
            yield


def xdo(*args):
    return sp.check_output(["xdotool", *map(str, args)], text=True,
                           env={**os.environ, "DISPLAY": os.environ["OUTER_DISPLAY"]}).strip()


def screen():
    if desktop != "sway":
        return ImageGrab.grab(xdisplay=os.environ["OUTER_DISPLAY"])
    return Image.open(BytesIO(sp.check_output(["grim", "-t", "ppm", "-"])))


def pixel(index):
    rgb = screen().getpixel((352, 320))
    return rgb[index] > 150 and rgb[(index+1)%3] < 115 and rgb[(index+2)%3] < 115


def clipboard(work):
    import numpy as np
    # Locate the center of the Disconnect button on each decorated window.
    bar = np.asarray(screen())[:,:,:3]
    y,x=np.where(np.all(bar==[225,29,72],axis=2))
    assert len(y)>100
    def click(dx):
        xdo("mousemove", int((x.min()+x.max())/2) - dx, int((y.min()+y.max())/2), "click", 1)
    def red_area():
        image=np.asarray(screen())[:,:,:3]
        return int(((image[:,:,0]>170)&(image[:,:,1]<90)&(image[:,:,2]<90)).sum())
    original=red_area()
    click(116)
    wait_for(lambda:original*.2 < red_area() < original*.88)
    click(116)
    wait_for(lambda:red_area()>.96*original)
    xdo("mousemove",520,374,"click",1)
    wait_for(lambda:pixel(1))
    xdo("key","x")
    wait_for(lambda:pixel(0))
    print("The video followed the file panel and accepted mouse and keyboard input again.")
    text = "Wayland 主控输入".encode()
    sp.run(["wl-copy","--type","text/plain;charset=utf-8"], input=text, check=True, timeout=4)
    wait_for(lambda: text in sp.run(["wl-paste"], capture_output=True, timeout=2).stdout)
    click(257)
    def pasted():
        return text in sp.run(["xclip", "-display", ":91", "-selection", "clipboard", "-o"],
                              capture_output=True, timeout=2).stdout
    wait_for(pasted)
    xdo("key","ctrl+v")
    wait_for(lambda:(work/"pasted").exists() and (work/"pasted").read_bytes()==text,5)
    print("Native paste shortcut reached the remote app.")
    reply = "远端正在回复".encode()
    sp.run(["xclip", "-display", ":91", "-selection", "clipboard", "-in"],
           input=reply, stdout=sp.DEVNULL, stderr=sp.DEVNULL, check=True)
    click(181)
    wait_for(lambda: reply in sp.run(["wl-paste"], capture_output=True, timeout=2).stdout)
    png = BytesIO()
    Image.new("RGB", (50, 28), (168, 82, 43)).save(png, "PNG")
    sp.run(["wl-copy", "--type", "image/png"], input=png.getvalue(), check=True)
    click(257)
    def same_image():
        reply = sp.run(["xclip", "-display", ":91", "-selection", "clipboard", "-t", "image/png", "-o"],
                       capture_output=True, timeout=2)
        return reply.stdout and Image.open(BytesIO(reply.stdout)).getpixel((4, 7))[:3] == (168, 82, 43)
    wait_for(same_image)
    sp.run(["wl-copy","--type","text/plain"],input=b"clear",check=True)
    click(181)
    def local_png():
        data=sp.run(["wl-paste","-t","image/png"],capture_output=True,timeout=2).stdout
        return data and Image.open(BytesIO(data)).getpixel((4,7))[:3]==(168,82,43)
    wait_for(local_png)
    local=work/"发送到 X11.txt"
    local.write_bytes(b"from-wayland"*5000)
    sp.run(["wl-copy","--type","text/uri-list"],input=(local.as_uri()+"\r\n").encode(),check=True)
    click(257)
    dest=work/"inbox"/local.name
    wait_for(dest.exists)
    assert dest.read_bytes()==local.read_bytes()
    item = work / "共享文件.txt"
    item.write_bytes(b"cross-desktop" * 2048)
    sp.run(["xclip", "-display", ":91", "-selection", "clipboard", "-t", "text/uri-list", "-in"],
           input=(item.as_uri()+"\r\n").encode(), stdout=sp.DEVNULL, stderr=sp.DEVNULL, check=True)
    click(181)
    dest = work / "Raydesk" / item.name
    wait_for(lambda: dest.as_uri().encode() in sp.run(["wl-paste", "-t", "text/uri-list"],
                                                     capture_output=True, timeout=2).stdout)
    assert dest.read_bytes() == item.read_bytes()
    print("Wayland GPUI and X11 exchanged text, PNG and a file.")


def exercise(app, work):
    assert "DISPLAY" not in os.environ
    from Xlib.display import Display
    d = Display(os.environ["OUTER_DISPLAY"])
    wid = next(w.id for w in d.screen().root.query_tree().children if w.get_geometry().width >= 780)
    d.close()
    xdo("windowfocus", "--sync", wid)
    print(xdo("getwindowgeometry", wid))
    xdo("mousemove", 510, 370)
    if desktop == "GNOME":
        time.sleep(1.4)
        xdo("key","Escape")
    time.sleep(3)
    assert app.poll() is None
    screen().save(ART / f"{prefix}-login.png")
    xdo("type", "alice")
    xdo("key", "Tab")
    xdo("type", "test-passphrase-long")
    xdo("key", "Return")
    time.sleep(1.2)
    screen().save(ART / f"{prefix}-home.png")
    xdo("key", "Return")
    wait_for(lambda: pixel(2), 12)
    xdo("mousemove", 520, 374, "click", 1)
    wait_for(lambda: pixel(1), 5)
    xdo("key", "x")
    wait_for(lambda: pixel(0), 5)
    def buffers():
        return Path(f"/proc/{app.pid}/maps").read_text().count("/memfd:raydesk-video")
    if os.getenv("EXPECT_WAYLAND_SHM"):
        assert buffers()==3, "Expected three shared video buffers"
    screen().save(ART / f"{prefix}-control.png")
    clipboard(work)
    cycles=int(os.getenv("CYCLES","3"))
    for n in range(cycles):
        if n:
            xdo("key","Return")
            wait_for(lambda:pixel(0),10)
            xdo("mousemove",520,374,"click",1)
            wait_for(lambda:pixel(1))
            xdo("key","x")
            wait_for(lambda:pixel(0))
        xdo("key","ctrl+shift+F12" if desktop == "GNOME" else "ctrl+alt+Escape")
        def hub_returned():
            rgb = screen().getpixel((352,320))[:3]
            return (rgb[0] > 220 and rgb[1] > 220 and rgb[2] > 220) or (rgb[0] < 55 and rgb[2] >= rgb[0])
        wait_for(hub_returned,3)
        try:
            wait_for(lambda:buffers()==0,3)
        except TimeoutError:
            raise AssertionError(f"{buffers()} video mappings still present after session {n+1}") from None
    print(f"Clean video teardown after {cycles} sessions.")
    print("GPUI native Wayland video, mouse, keyboard and disconnect passed.")


with tempfile.TemporaryDirectory() as tmp:
    work = Path(tmp)
    log=work/"viewer.log"
    with network(work) as ice, server(work, ice) as url, x11_host(work, url), log.open("w") as errors, process(
        BIN / "raydesk", env={"RAYDESK_SERVER": url, "HOME": str(work), "RAYDESK_RENDER_LOG": "1"},stderr=errors
    ) as app:
        try:
            exercise(app, work)
            if os.getenv("EXPECT_WAYLAND_SHM"):
                trace=log.read_text()
                assert "Wayland shared video" in trace and "Wayland direct decode" in trace, "Missing native video"
        except Exception:
            screen().save(ART / f"{prefix}-failure.png")
            raise
        finally:
            print(log.read_text())
