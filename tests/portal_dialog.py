"""Interact with the permission prompts inside the private test compositor."""
import os
import subprocess as sp
import time
from PIL import ImageGrab
from harness import ART, wait_for

desktop = os.environ["PORTAL_TEST_DESKTOP"]
# Nothing on a screen of its own, where keys are pressed by a device.
display = os.environ.get("TEST_DISPLAY")


def xdo(*args):
    sp.run(["xdotool", *map(str, args)], check=True, env={**os.environ, "DISPLAY": display})


def leave_overview():
    """GNOME starts with an overview of its windows, which takes the first key for itself."""
    if desktop != "GNOME":
        return
    time.sleep(.5)
    if display:
        xdo("mousemove", 520, 507, "key", "Escape")
    else:
        from seat.keyboard import press
        press("Escape")
    time.sleep(.6)


def choose(allow, second=False):
    """GNOME shares the only screen, or the second of two."""
    if desktop == "KDE":
        import pyatspi as spi
        # The newer names are those of Plasma 6.8.
        labels = ("Share", "Allow") if allow else ("Cancel", "Deny")

        def dialog_button():
            return spi.findDescendant(spi.Registry.getDesktop(0),
                lambda a: a.name in labels and a.getRole() == spi.ROLE_PUSH_BUTTON)
        assert wait_for(dialog_button).queryAction().doAction(0)
        return
    if not display:
        from seat.keyboard import press
        time.sleep(3)
        share = ["Tab", "Tab", "Tab", "space", "Tab", "Tab"] if second else ["shift+Tab", "shift+Tab"]
        press(*(["Tab", "space", *share, "space"] if allow else ["Escape"]))
        return
    # The nested shell starts in overview mode. Its dialog has keyboard focus.
    def dialog():
        img = ImageGrab.grab(xdisplay=display)
        w,h = map(int, os.environ["PORTAL_TEST_SIZE"].split("x"))
        x, y = w//2, h//2
        if img.getpixel((x-254, y-176))[0] > 220 and img.getpixel((x+258, y-221))[0] < 120:
            return img
    try:
        wait_for(dialog).save(ART / "gnome-consent.png")
    except TimeoutError:
        ImageGrab.grab(xdisplay=display).save(ART / "gnome-dialog-timeout.png")
        raise
    time.sleep(.35)
    if allow:
        xdo("key", "Tab", "space", "sleep", .3, "key", "shift+Tab", "shift+Tab", "space")
    else:
        xdo("key", "Escape")
