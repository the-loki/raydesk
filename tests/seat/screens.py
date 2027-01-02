"""Clicks reach the right place of a desktop with two screens, which Plasma shares both at once and GNOME one of."""
from pathlib import Path
import sys
import tempfile
import time

sys.path.insert(0, "tests")
from playwright.sync_api import sync_playwright

from browser_page import connect, sign_in_here
from harness import host, process, register_host_code, server, wait_for
from portal_dialog import choose, leave_overview

# One window for each screen. It tells which one it is on and where it is clicked.
SURFACE = """
import sys, gi
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk, Gdk
def note(text):
    with open(sys.argv[1], "a") as f:
        f.write(text + "\\n")
display = Gdk.Display.get_default()
for number in range(display.get_n_monitors()):
    area = display.get_monitor(number).get_geometry()
    window = Gtk.Window()
    window.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
    window.connect("button-press-event", lambda w, e, a: note(f"{round(a.x + e.x)} {round(a.y + e.y)}"), area)
    window.fullscreen_on_monitor(Gdk.Screen.get_default(), number)
    window.show_all()
    note(f"screen {area.x} {area.y} {area.width} {area.height}")
Gtk.main()
"""

with tempfile.TemporaryDirectory() as tmp, sync_playwright() as pw:
    work = Path(tmp)
    log = work / "events"
    with server(work) as url, process(sys.executable, "-c", SURFACE, log, env={"GDK_BACKEND": "wayland"}):
        wait_for(lambda: log.exists() and log.read_text().count("screen") == 2)
        screens = [[int(n) for n in line.split()[1:]] for line in log.read_text().splitlines()]
        leave_overview()
        with host(work, url, register_host_code(url)):
            browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
            page = browser.new_page()
            page.goto(url)
            sign_in_here(page)
            connect(page)
            choose(True, second=True)
            video = page.locator("video")
            wait_for(lambda: video.evaluate("v=>v.videoWidth"))
            size = video.evaluate("v=>[v.videoWidth,v.videoHeight]")
            shared, origin = [s for s in screens if s[2:] == size], (0, 0)
            if shared:
                origin = shared[0][:2]
            else:
                shared = screens
                assert size == [max(x + w for x, _, w, _ in screens), max(y + h for _, y, _, h in screens)], (size, screens)
            time.sleep(1.5)
            # The page shows the picture smaller than it is.
            box = video.bounding_box()
            scale = min(box["width"] / size[0], box["height"] / size[1])
            left, top = (box["x"] + (box["width"] - size[0] * scale) / 2, box["y"] + (box["height"] - size[1] * scale) / 2)
            # Back and forth, as desktops may slow a pointer down between two screens.
            for x, y, w, h in shared * 5:
                middle = (x + w // 2, y + h // 2)
                before = log.read_text()
                page.mouse.click(left + (middle[0] - origin[0]) * scale, top + (middle[1] - origin[1]) * scale)
                wait_for(lambda: log.read_text() != before, 3)
                clicked = [int(n) for n in log.read_text().split("\n")[-2].split()]
                assert all(abs(a - b) <= 1 / scale + 1 for a, b in zip(clicked, middle)), (clicked, middle, screens)
                print("Clicked", clicked, "instead of", middle, "on the screen", (x, y, w, h))
            page.keyboard.press("a")
            browser.close()
