"""Recognizes Raydesk's own surfaces and test pictures by color, and the pointer over them."""
from pathlib import Path
import os
import struct
import time

from PIL import Image, ImageChops, ImageGrab

from harness import wait_for

PAGE = (21, 21, 23)
FLOATING = (33, 33, 37)
CONTROLLED = (42, 28, 30)
# The round button of the account, left of its letter. It darkens a little under the pointer.
ACCOUNT = (56, 56, 61)


def is_close(rgb, wanted, tolerance=3):
    return all(abs(value - other) <= tolerance for value, other in zip(rgb, wanted))


def is_hub_background(rgb):
    """The bare page of the main window, without a dialog over it."""
    return is_close(rgb, PAGE)


def is_floating_surface(rgb):
    """A menu, a list beside it, or a dialog."""
    return is_close(rgb, FLOATING, 1)


def is_controlled(rgb):
    """The bar about this computer while someone controls it."""
    return is_close(rgb, CONTROLLED)


def is_account(rgb):
    return is_close(rgb, ACCOUNT, 7)


def is_yellow(rgb):
    """The logo and the button for the next step, also while the pointer is over it."""
    return rgb[0] >= 210 and 165 <= rgb[1] <= 220 and rgb[2] <= 95


def is_green(rgb):
    """The light of a computer that is online, and a switch that is on."""
    return rgb[1] >= 150 and rgb[0] <= 120 and rgb[2] <= 140


def is_dominant_channel(rgb, index, high=150, low=115):
    return (
        rgb[index] > high
        and rgb[(index + 1) % 3] < low
        and rgb[(index + 2) % 3] < low
    )


def framebuffer(directory):
    """The whole screen of an Xvfb with -fbdir. Unlike a screenshot, it contains the pointer."""
    raw = (Path(directory) / "Xvfb_screen0").read_bytes()
    header = struct.unpack(">25I", raw[:100])
    size, stride, start = header[4:6], header[12], header[0] + header[19] * 12
    return Image.frombuffer("RGB", size, raw[start:], "raw", "BGRX", stride, 1)


def check_pointer(drv, directory):
    """The picture shows the remote pointer, so the local one hides there and only there."""

    display = drv.display or os.environ["DISPLAY"]

    def drawn():
        where = drv.xdo("getmouselocation", "--shell").splitlines()
        x, y = (int(line.split("=")[1]) for line in where[:2])
        area = (max(x - 2, 0), max(y - 2, 0), x + 12, y + 16)
        content = ImageGrab.grab(xdisplay=display).convert("RGB")
        changed = ImageChops.difference(framebuffer(directory).crop(area), content.crop(area))
        return changed.getbbox() is not None

    middle = drv.canvas_point(0.3, 0.3)
    for name, point, expected in (
        ("picture", middle, False),
        ("edge", (3, drv.size[1] // 2), True),
        ("picture", middle, False),
        ("logo", (27, 27), True),
        ("picture", middle, False),
    ):
        drv.move_point(*point)
        time.sleep(0.3)
        assert drawn() == expected, f"Pointer on the {name}: expected drawn={expected}"
    drv.xdo("key", "a")
    time.sleep(0.3)
    assert not drawn(), "Typing brought the pointer back"
    # Straight from the picture to another window, without touching an edge of this one.
    width, height = ImageGrab.grab(xdisplay=display).size
    drv.xdo("mousemove", width - 20, height - 20)
    for _ in range(4):
        time.sleep(0.3)
        assert drawn(), "The pointer stayed hidden outside the window"
    drv.move_point(*middle)
    time.sleep(0.3)
    assert not drawn(), "The pointer did not hide again"
    print("The local pointer hides over the picture only.")


def check_bar(drv, is_direct, beside):
    """The performance bar leaves the video direct. The picture goes on under it and beside it."""
    drv.toggle_perf_bar(pause=0.6)
    assert is_direct(), "The performance bar stopped the direct video"
    for act, channel in ((drv.click_canvas, 1), (lambda: drv.xdo("key", "x"), 0)):
        act()
        wait_for(lambda: drv.canvas_has_channel(channel), 4)
        wait_for(lambda: is_dominant_channel(drv.window_pixel(*beside), channel), 4)
        under = drv.window_pixel(drv.size[0] // 2, 12)
        assert 45 < under[channel] < 110, f"The performance bar shows {under}"
    drv.save_native_screenshot("performance-bar")
    drv.toggle_perf_bar(pause=0.4)
    wait_for(is_direct, 4)
    print("The video stayed direct under the performance bar.")
