"""Emulated devices on a real X server: the settings of the user, and somebody who switches to another terminal."""
from pathlib import Path
import re
import subprocess as sp
import sys
import tempfile
import time

sys.path.insert(0, "tests")
from playwright.sync_api import sync_playwright

from browser_page import check_input, connect, enroll, pixel
from harness import host, network, process, server, wait_for

SURFACE = """
import sys, tkinter as tk
root = tk.Tk()
root.overrideredirect(True)
root.geometry("800x600+0+0")
root.configure(background="#204cdb")
def note(entry):
    with open(sys.argv[1], "a") as f:
        f.write(entry + "\\n")
def key(e):
    note(e.keysym)
    if e.keysym == "x":
        root.configure(background="#e52f2f")
def button(e):
    note(f"button {e.num}")
    if e.num == 1:
        root.configure(background="#12bb54")
root.bind("<KeyPress>", key)
root.bind("<ButtonPress>", button)
root.focus_force()
note("start")
root.mainloop()
"""


# What the devices of the computer send, without the names of the keys.
sent = Path("target/seat/out/events")


def devices():
    return Path("/proc/bus/input/devices").read_text().count('Name="Raydesk ')


def joysticks():
    """Those of the devices that old games take for a joystick, which would never stand still."""
    found = Path("/proc/bus/input/devices").read_text().split("\n\n")
    return [text for text in found if 'Name="Raydesk ' in text and re.search(r"Handlers=.*\bjs\d", text)]


def go_to(terminal):
    Path("/tmp/terminal").write_text(str(terminal))
    wait_for(lambda: Path("/sys/class/tty/tty0/active").read_text() == f"tty{terminal}\n", 5)


# New keyboards get the layout of the system, not this one.
sp.run(["setxkbmap", "-layout", "de", "-variant", "nodeadkeys"], check=True)
with tempfile.TemporaryDirectory() as tmp, sync_playwright() as pw:
    work = Path(tmp)
    log = work / "events"
    with network() as settings, server(work, settings) as url:
        browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
        page = browser.new_page()
        page.set_default_timeout(5000)
        code = enroll(page, url)
        with process(sys.executable, "-c", SURFACE, log), host(work, url, code):
            wait_for(log.exists)
            connect(page)
            pixel(page, 2)
            # Like a desktop that turns the buttons of every new mouse around.
            wait_for(lambda: devices() == 3, 5)
            assert not joysticks(), joysticks()
            for name in ("Raydesk mouse", "Raydesk pointer"):
                turned = ["xinput", "set-prop", name, "libinput Left Handed Enabled", "1"]
                wait_for(lambda: sp.run(turned, stderr=sp.DEVNULL).returncode == 0, 3)
            # The server lists devices that it does not read yet.
            sp.run(["xinput", "disable", "Raydesk mouse"], check=True)
            time.sleep(1.5)
            sp.run(["xinput", "enable", "Raydesk mouse"], check=True)
            time.sleep(.5)
            log.write_text("")
            check_input(page)
            for key in ("KeyY", "Semicolon", "Minus"):
                page.keyboard.press(key)
            page.keyboard.down("AltRight")
            page.keyboard.press("KeyQ")
            page.keyboard.up("AltRight")
            expected = ["z", "odiaeresis", "ssharp", "ISO_Level3_Shift", "at"]
            wait_for(lambda: log.read_text().split("\n")[-6:-1] == expected, 3)
            assert "button 1" in log.read_text() and "button 3" not in log.read_text(), log.read_text()
            wait_for(lambda: "KEYBOARD_KEY" in sent.read_text() and "POINTER_BUTTON" in sent.read_text(), 3)
            print("The emulated devices have the layout of the user and the buttons of the controller.")

            page.keyboard.down("a")
            go_to(3)
            # The key that is still down would change what somebody types there.
            wait_for(lambda: devices() == 0, 1)
            time.sleep(.3)
            before = len(sent.read_text())
            page.keyboard.up("a")
            page.keyboard.type("secret")
            time.sleep(.5)
            after = sent.read_text()[before:]
            assert "KEYBOARD_KEY" not in after, after
            go_to(1)
            log.write_text("")
            page.keyboard.press("KeyY")
            wait_for(lambda: log.read_text() == "z\n", 3)
            print("Nothing reached the other terminal, and the desktop took the input again.")
        browser.close()
