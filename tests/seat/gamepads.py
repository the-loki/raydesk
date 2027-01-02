"""Gamepads of the browser and of the app work in programs of the other computer, which turn their motors."""
import fcntl
import os
from pathlib import Path
import re
import struct
import sys
import tempfile
import threading
import time

sys.path.insert(0, "tests")
from playwright.sync_api import sync_playwright

from browser_page import connect, enroll
from gpui_driver import launch_gpui
from harness import BIN, host, network, process, server, wait_for, x11_display

# A gamepad as browsers show it, as there is none at this computer.
PAD = """
const button = () => ({pressed: false, value: 0})
window.pad = {
    index: 0, mapping: 'standard', axes: [0, 0, 0, 0], buttons: Array.from({length: 17}, button), played: [],
    vibrationActuator: {
        playEffect: async (kind, {strongMagnitude, weakMagnitude}) => pad.played.push([strongMagnitude, weakMagnitude]),
        reset: async () => pad.played.push('reset'),
    },
}
window.pads = [pad, null, null, null]
navigator.getGamepads = () => pads
"""
EVENT = struct.Struct("2q2Hi")
KEY, ABSOLUTE, EFFECT = 1, 3, 0x15
# The app has a display of its own, which is always one of X11.
on_wayland = os.environ.get("WAYLAND_DISPLAY")


def found():
    """The devices of the emulated gamepads."""
    devices = Path("/proc/bus/input/devices").read_text().split("\n\n")
    ours = [text for text in devices if "X-Box 360" in text]
    return [Path("/dev/input") / re.search(r"event\d+", text)[0] for text in ours]


def go_to(terminal):
    Path("/tmp/terminal").write_text(str(terminal))
    wait_for(lambda: Path("/sys/class/tty/tty0/active").read_text() == f"tty{terminal}\n", 5)


class Game:
    def __init__(self, path):
        self.file = os.open(path, os.O_RDWR | os.O_NONBLOCK)
        self.state = {}

    def reads(self, expected):
        try:
            while data := os.read(self.file, EVENT.size):
                _, _, kind, code, value = EVENT.unpack(data)
                self.state[kind, code] = value
        except BlockingIOError:
            pass
        return expected.items() <= self.state.items()

    def rumble(self, strong, weak, ms):
        # The kernel puts in the number of the effect.
        effect = bytearray(struct.pack("=HhHHHHHxxHH28x", 0x50, -1, 0, 0, 0, ms, 0, strong, weak))
        started = time.monotonic()
        fcntl.ioctl(self.file, 0x40304580, effect)
        assert time.monotonic() - started < .5, "The game had to wait"
        number = struct.unpack_from("=h", effect, 2)[0]
        os.write(self.file, EVENT.pack(0, 0, EFFECT, number, 1))


class Played:
    """A gamepad of Sony that somebody at this computer holds. Its buttons are in another order."""
    KEYS = [code for code in range(0x130, 0x13f) if code not in (0x132, 0x135)]
    AXES = {0: (0, 255), 1: (0, 255), 2: (0, 255), 3: (0, 255), 4: (0, 255), 5: (0, 255), 16: (-1, 1), 17: (-1, 1)}

    def __init__(self):
        self.file = os.open("/dev/uinput", os.O_RDWR)
        codes = [(KEY, 0x65, self.KEYS), (ABSOLUTE, 0x67, self.AXES), (EFFECT, 0x6b, [0x50, 0x51, 0x58, 0x59, 0x5a, 0x60])]
        for kind, number, all_codes in codes:
            fcntl.ioctl(self.file, 0x40045564, kind)
            for code in all_codes:
                fcntl.ioctl(self.file, 0x40045500 | number, code)
        for code, (least, most) in self.AXES.items():
            rest = 128 if code in (0, 1, 3, 4) else 0
            fcntl.ioctl(self.file, 0x401C5504, struct.pack("=Hxx6i", code, rest, least, most, 0, 0, 0))
        name = b"Sony Interactive Entertainment Wireless Controller"
        fcntl.ioctl(self.file, 0x405C5503, struct.pack("=4H80sI", 3, 0x054C, 0x09CC, 0x8111, name, 4))
        fcntl.ioctl(self.file, 0x5501)
        self.effects, self.turned = {}, []
        threading.Thread(target=self.serve, daemon=True).start()

    def put(self, *events):
        os.write(self.file, b"".join(EVENT.pack(0, 0, *event) for event in [*events, (0, 0, 0)]))

    def serve(self):
        """Keeps the effects of programs, as the driver of a real one does."""
        while True:
            _, _, kind, code, value = EVENT.unpack(os.read(self.file, EVENT.size))
            if kind == EFFECT and value and code in self.effects:
                self.turned.append(self.effects[code])
            elif (kind, code) == (0x101, 1):
                upload = bytearray(struct.pack("=I100x", value & 0xffffffff))
                fcntl.ioctl(self.file, 0xC06855C8, upload)
                self.effects[struct.unpack_from("=h", upload, 10)[0]] = struct.unpack_from("=2H", upload, 24)
                fcntl.ioctl(self.file, 0x406855C9, bytes(upload))
            elif (kind, code) == (0x101, 2):
                erase = bytearray(struct.pack("=I8x", value & 0xffffffff))
                fcntl.ioctl(self.file, 0xC00C55CA, erase)
                fcntl.ioctl(self.file, 0x400C55CB, bytes(erase))


def threads():
    """Those of the library that reads gamepads."""
    names = [name.read_text() for name in Path("/proc").glob("[0-9]*/task/*/comm")]
    return sum("gilrs" in name for name in names)


def app(work, url):
    """The app reads the gamepads of this computer, and so those that are emulated here as well."""
    held = Played()
    with x11_display(":92", "1152x800x24") as display:
        os.environ.update(DISPLAY=display, XDG_SESSION_TYPE="x11")
        os.environ.pop("WAYLAND_DISPLAY", None)
        with launch_gpui(work, url) as drv:
            path = wait_for(found, 15)[0]
            wait_for(lambda: os.access(path, os.R_OK | os.W_OK), 3)
            game = Game(path)
            # The square, the left end of the left stick and half of the right trigger.
            held.put((KEY, 0x134, 1), (ABSOLUTE, 0, 0), (ABSOLUTE, 5, 128), (ABSOLUTE, 17, 1))
            wait_for(lambda: game.reads({(KEY, 0x133): 1, (ABSOLUTE, 0x11): 1}), 2)
            assert game.state[ABSOLUTE, 0] < -32000, game.state
            assert abs(game.state[ABSOLUTE, 5] - 128) < 3, game.state
            print("The gamepad of another maker has its buttons in the right places.")
            game.rumble(0xffff, 0, 300)
            wait_for(lambda: any(strong > 60000 for strong, _ in held.turned), 2)
            print("The game turned its motors.")
            # Without a window of its own in front, a display gives the keys to the one below the pointer.
            drv.xdo("mousemove", "1", "1", "windowfocus", "1")
            wait_for(lambda: game.reads({(KEY, 0x133): 0, (ABSOLUTE, 0): 0}), 2)
            print("It rests while another window is in front.")

            before = threads()
            assert before, "The library has other names for its threads"
            drv.xdo("windowfocus", "--sync", drv.wid)
            drv.disconnect_shortcut()
            wait_for(lambda: not found(), 5)
            drv.wait_connect_ready()
            drv.connect_first()
            path = wait_for(found, 15)[0]
            wait_for(lambda: os.access(path, os.R_OK | os.W_OK), 3)
            held.turned.clear()
            Game(path).rumble(0xffff, 0, 300)
            wait_for(lambda: any(strong > 60000 for strong, _ in held.turned), 2)
            assert threads() == before, "A session left a thread behind"
            print("The next session has the gamepad as well.")


with tempfile.TemporaryDirectory() as tmp, sync_playwright() as pw:
    work = Path(tmp)
    with network() as settings, server(work, settings) as url:
        browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
        page = browser.new_page()
        page.set_default_timeout(5000)
        page.add_init_script(PAD)
        code = enroll(page, url)
        with host(work, url, code):
            connect(page)
            [path] = wait_for(found, 10)
            wait_for(lambda: os.access(path, os.R_OK | os.W_OK), 3)
            game = Game(path)
            page.evaluate("""() => {
                pad.buttons[0] = pad.buttons[14] = {pressed: true, value: 1}
                pad.buttons[7] = {pressed: true, value: .4}
                pad.axes = [-1, 1, 0, .5]
            }""")
            expected = {(KEY, 0x130): 1, (ABSOLUTE, 0x10): -1, (ABSOLUTE, 5): 102, (ABSOLUTE, 0): -32767,
                        (ABSOLUTE, 1): 32767, (ABSOLUTE, 4): 16384}
            wait_for(lambda: game.reads(expected), 2)
            page.evaluate("pad.buttons[0] = {pressed: false, value: 0}")
            wait_for(lambda: game.reads({(KEY, 0x130): 0}), 2)
            print("Buttons, sticks and triggers arrived at the emulated gamepad.")

            game.rumble(0xffff, 0x3300, 300)
            wait_for(lambda: page.evaluate("pad.played.length"), 1)
            assert page.evaluate("pad.played[0]") == [1, .2], page.evaluate("pad.played")
            wait_for(lambda: page.evaluate("pad.played.at(-1)") == "reset", 1)
            print("The game turned the motors, which stopped after their time.")

            # A stick is hardly ever still, which must not keep anything else from happening.
            page.evaluate("pad.played.length = 0; setInterval(() => pad.axes[2] = Math.random(), 10); 0")
            game.rumble(0xffff, 0, 2500)
            time.sleep(2)
            played = page.evaluate("pad.played")
            assert len(played) > 4 and "reset" not in played, played
            print("The motors go on for as long as the game wants.")

            page.evaluate("pads[1] = {...pad, index: 1}")
            wait_for(lambda: len(found()) == 2, 2)
            go_to(3)
            wait_for(lambda: not found(), 1)
            # An X server that has not left its terminal yet does not notice that it is back.
            time.sleep(.5)
            go_to(1)
            wait_for(lambda: len(found()) == 2, 2)
            page.evaluate("pads = [null, null, null, null]")
            wait_for(lambda: not found(), 2)
            print("Gamepads come and go, and are not there for another terminal.")
            # The computer has one session at a time.
            page.goto("about:blank")
            app(work, url)
        # The programs on the screen of the computer are not for somebody who sees another desktop.
        if not on_wayland:
            again = [BIN / "raydesk", "--config", work / "machine.json", "run"]
            with x11_display(":93") as display, process(*again, env={"DISPLAY": display}):
                page.goto(url)
                connect(page)
                page.get_by_text("对方电脑不支持手柄").wait_for()
                assert not found(), found()
                print("A desktop without a screen has no gamepads.")
        browser.close()
