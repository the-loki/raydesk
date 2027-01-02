"""Recognizes Raydesk's own surfaces and test pictures by color, and the pointer over them."""
from pathlib import Path
import os
import struct
import time

from PIL import Image, ImageChops, ImageGrab

from harness import wait_for

WINDOW = (236, 236, 238)
FLOATING = (255, 255, 255)
# The button that stops whoever controls this computer, also while the pointer is over it.
CONTROLLED = (205, 77, 68)
# Behind the first letter of the account.
ACCOUNT = (211, 213, 218)


def is_close(rgb, wanted, tolerance=3):
    return all(abs(value - other) <= tolerance for value, other in zip(rgb, wanted))


def is_hub_background(rgb):
    """The bare main window, without a dialog over it."""
    return is_close(rgb, WINDOW)


def is_bar(rgb, channel):
    """Dark gray over a picture in one color, which shines through."""
    others = [value for index, value in enumerate(rgb) if index != channel]
    return 65 < rgb[channel] < 110 and rgb[channel] > max(others) + 20


def is_floating_surface(rgb):
    """A menu, a list beside it, or a dialog."""
    return is_close(rgb, FLOATING, 1)


def is_controlled(rgb):
    """What stands beside the sheet while someone controls this computer."""
    return is_close(rgb, CONTROLLED, 9)


def is_account(rgb):
    return is_close(rgb, ACCOUNT)


def is_yellow(rgb):
    """The logo."""
    return rgb[0] >= 210 and 165 <= rgb[1] <= 220 and rgb[2] <= 95


def is_green(rgb):
    """The light of a computer that is online."""
    return rgb[1] >= 130 and rgb[0] <= 120 and rgb[2] <= 140


def is_on(rgb):
    """A switch that is on, also while the pointer is over it."""
    return max(rgb) < 80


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


def check_bar(drv, is_direct):
    """The performance bar leaves the video direct. The picture goes on under it."""
    drv.toggle_perf_bar(pause=0.6)
    assert is_direct(), "The performance bar stopped the direct video"
    for act, channel in ((drv.click_canvas, 1), (lambda: drv.xdo("key", "x"), 0)):
        act()
        wait_for(lambda: drv.canvas_has_channel(channel), 4)
        # Under the texts, all along the bar, and nothing of it below.
        for aside in (-100, 0, 100):
            wait_for(lambda: is_bar(drv.window_pixel(drv.size[0] // 2 + aside, 23), channel), 4)
        wait_for(lambda: drv.window_pixel(drv.size[0] // 2, 28)[channel] > 150, 4)
        # Its ground is denser while the pointer is over it.
        drv.move_point(drv.size[0] // 2, 14)
        wait_for(lambda: 30 < max(drv.window_pixel(drv.size[0] // 2, 23)) < 65, 4)
        drv.move_point(drv.size[0] // 2, drv.size[1] // 2)
        wait_for(lambda: is_bar(drv.window_pixel(drv.size[0] // 2, 23), channel), 4)
    drv.save_native_screenshot("performance-bar")
    drv.toggle_perf_bar(pause=0.4)
    wait_for(is_direct, 4)
    print("The video stayed direct under the performance bar.")
