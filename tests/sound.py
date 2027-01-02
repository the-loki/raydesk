"""What one computer plays is heard at the other one, on the same side, soon and without gaps."""
from array import array
from contextlib import ExitStack, contextmanager
import math
import os
from pathlib import Path
import statistics
import subprocess as sp
import sys
import tempfile
import threading
import time

sys.path.insert(0, "tests")
from playwright.sync_api import sync_playwright

from browser_page import connect, disconnect, enroll, open_session_popover
from gpui_driver import launch_gpui
from harness import host, network, process, server, wait_for, x11_display

RATE = 48000
FORMAT = ["--format=float32le", f"--rate={RATE}", "--channels=2"]

PIPEWIRE = "--pipewire" in sys.argv
MICROPHONE = (
    ["module-null-sink", "media.class=Audio/Source/Virtual", "sink_name=microphone"]
    if PIPEWIRE
    else ["module-null-source", "source_name=microphone"]
)


@contextmanager
def computer(work, name):
    """A sound server of its own, whose speakers nobody hears, and with a microphone."""
    place = work / name
    place.mkdir(mode=0o700)
    # On one bus there could be only one of them.
    bus = f"unix:path={place}/bus"
    env = {"XDG_RUNTIME_DIR": str(place), "PULSE_SERVER": f"unix:{place}/pulse/native", "DBUS_SESSION_BUS_ADDRESS": bus}
    if PIPEWIRE:
        programs = [["pipewire"], ["wireplumber"], ["pipewire-pulse"]]
        env["XDG_CONFIG_HOME"] = str(place)
        # In virtual machines it works in long steps, so the sound of a shared one comes in portions.
        step = 1024 if name == "there" else 128
        for program, properties, setting in (
            ("pipewire", "context", f"default.clock.min-quantum = {step}"),
            ("pipewire-pulse", "pulse", f"pulse.min.quantum = {step}/48000"),
        ):
            steps = place / f"pipewire/{program}.conf.d/steps.conf"
            steps.parent.mkdir(parents=True)
            rule = f"{{ matches = [ {{ cpu.vm.name = !null }} ] actions = {{ update-props = {{ {setting} }} }} }}"
            steps.write_text(f"{properties}.properties = {{ {setting} }}\n{properties}.properties.rules = [ {rule} ]\n")
    else:
        programs = [["pulseaudio", "-n", "--daemonize=no", "--exit-idle-time=-1", "--log-level=error", "-L", "module-native-protocol-unix"]]
    with process("dbus-daemon", "--session", "--nofork", f"--address={bus}"), ExitStack() as running:
        wait_for((place / "bus").exists)
        for program in programs:
            running.enter_context(process(*program, env=env))
            # The others give up if they come before this one.
            wait_for(lambda: not PIPEWIRE or (place / "pipewire-0").exists())
        env = {"PULSE_SERVER": env["PULSE_SERVER"]}
        wait_for(lambda: sp.run(["pactl", "info"], env={**os.environ, **env}, capture_output=True).returncode == 0)
        pactl(env, "load-module", "module-null-sink", "sink_name=out")
        pactl(env, "load-module", *MICROPHONE)
        chosen = ["pactl", "set-default-sink", "out"]
        wait_for(lambda: sp.run(chosen, env={**os.environ, **env}).returncode == 0)
        yield env


def pactl(env, *command):
    return sp.check_output(["pactl", *command], env={**os.environ, **env}, text=True)


@contextmanager
def playing(env, sample):
    """Plays what the function gives for the number of each sample, on the left only."""
    stop = threading.Event()
    with process("pacat", "--playback", "--latency-msec=100", *FORMAT, env=env, stdin=sp.PIPE) as player:
        def feed():
            start = 0
            while not stop.is_set():
                values = array("f", (value for i in range(start, start + 480) for value in (sample(i), 0)))
                try:
                    player.stdin.write(values.tobytes())
                except (BrokenPipeError, ValueError):
                    return
                start += 480

        threading.Thread(target=feed, daemon=True).start()
        try:
            yield
        finally:
            stop.set()


class Listener:
    """Hears what the speakers of a computer play, and when."""

    def __init__(self, recorder):
        self.recorder = recorder
        self.heard = []
        threading.Thread(target=self.listen, daemon=True).start()

    def listen(self):
        rest = b""
        while data := self.recorder.stdout.read1(65536):
            data = rest + data
            whole = len(data) // 8 * 8
            rest = data[whole:]
            self.heard.append((time.monotonic(), array("f", data[:whole])))

    def since(self, start, side=0):
        return [value for at, values in list(self.heard) if at >= start for value in values[side::2]]

    def beeps(self, start):
        """When each one began, from the time at which its last sample was known."""
        found, silent = [], True
        for at, values in list(self.heard):
            left = values[0::2]
            for i, value in enumerate(left):
                if silent and abs(value) > .1 and at >= start:
                    found.append(at - (len(left) - i) / RATE)
                    silent = False
                elif not silent and found and at - (len(left) - i) / RATE > found[-1] + .15:
                    silent = True
        return found


@contextmanager
def listening(env):
    with process("parec", "--device=out.monitor", "--latency-msec=5", *FORMAT, env=env, stdout=sp.PIPE) as recorder:
        yield Listener(recorder)


def loudness(samples):
    return math.sqrt(sum(value * value for value in samples) / max(1, len(samples)))


def tone(i):
    return math.sin(i * 440 / RATE * math.tau) / 2


def beep(i):
    """10 ms of each 300."""
    return tone(i) * 1.8 if i % 14400 < 480 else 0


def check(there, here, name):
    """Sound of the computer there is heard here."""
    with listening(here) as listener, playing(there, tone):
        wait_for(lambda: loudness(listener.since(time.monotonic() - .2)) > .3, 10)
        time.sleep(.5)
        start = time.monotonic()
        time.sleep(3)
        left, right = (listener.since(start, side) for side in (0, 1))
    assert abs(loudness(left) - .354) < .03, loudness(left)
    assert loudness(right) < .03, f"The sides are mixed: {loudness(right)}"
    # A busy browser makes some of it up, which changes single periods of the tone.
    rising = [i for i in range(1, len(left)) if left[i - 1] < 0 <= left[i]]
    periods = [b - a for a, b in zip(rising, rising[1:])]
    assert abs(statistics.median(periods) - RATE / 440) < 1, periods
    broken = sum(abs(period - RATE / 440) > 10 for period in periods)
    parts = [loudness(left[i:i + 480]) for i in range(0, len(left) - 480, 480)]
    gaps = sum(part < .28 for part in parts)

    with listening(there) as source, listening(here) as listener:
        with playing(there, beep):
            time.sleep(1)
            start = time.monotonic()
            time.sleep(4)
        time.sleep(.3)
        began, arrived = source.beeps(start), listener.beeps(start)
    delays = [min((b - a for b in arrived if b > a), default=9) * 1000 for a in began[1:-1]]
    assert len(delays) > 8, (began, arrived)
    delay = statistics.median(delays)
    print(f"{name}: {gaps} of {len(parts)} parts too quiet, {broken} of {len(periods)} periods changed, heard after {delay:.0f} ms (at most {max(delays):.0f})")
    assert gaps <= 2, [round(part, 2) for part in parts]
    assert delay < (160 if PIPEWIRE else 120), delays


def check_again(there, here):
    """It was off, when nobody listened, and is on again. Then the user there takes other speakers."""
    with listening(here) as listener, playing(there, tone):
        wait_for(lambda: loudness(listener.since(time.monotonic() - .2)) > .3, 3)
    pactl(there, "load-module", "module-null-sink", "sink_name=other")
    pactl(there, "set-default-sink", "other")
    with listening(here) as listener, playing(there, tone):
        wait_for(lambda: loudness(listener.since(time.monotonic() - .2)) > .3, 6)
    pactl(there, "set-default-sink", "out")


def captures(env):
    """Whether any program listens to that computer."""
    return len(pactl(env, "list", "short", "source-outputs").splitlines())


def in_browser(page, there, here):
    connect(page)
    wait_for(lambda: captures(there) == 1)
    check(there, here, "Browser")
    for row, listeners in ((1, 0), (0, 1)):
        open_session_popover(page, "sound")
        page.screenshot(path="target/qa/web-sound.png")
        page.locator("#popover-choices").get_by_role("radio").nth(row).click()
        wait_for(lambda: captures(there) == listeners, 3)
    check_again(there, here)
    disconnect(page)


def in_app(app, there, here):
    wait_for(lambda: captures(there) == 1, 15)
    check(there, here, "App")
    app.missing.discard("sound")
    for row, listeners in ((1, 0), (0, 1)):
        app.toggle_session_menu()
        app.choose_picture("sound", row, 2)
        app.close_session_menu()
        wait_for(lambda: captures(there) == listeners, 3)
    app.toggle_session_menu()
    app.click_session_menu("sound", pause=.3)
    app.save_native_screenshot("sound")
    app.close_session_menu()
    check_again(there, here)


with tempfile.TemporaryDirectory() as tmp, sync_playwright() as pw:
    work = Path(tmp)
    with network() as settings, server(work, settings) as url, computer(work, "there") as there, computer(work, "here") as here:
        browser = pw.chromium.launch(
            executable_path="/usr/bin/chromium", headless=False, env={**os.environ, **here}, ignore_default_args=["--mute-audio"]
        )
        page = browser.new_page()
        page.set_default_timeout(5000)
        code = enroll(page, url)
        with host(work, url, code, env=there):
            if "--native" not in sys.argv:
                in_browser(page, there, here)
            browser.close()
            if "--web" not in sys.argv:
                os.environ.update(VK_ICD_FILENAMES="/dev/null")
                with x11_display(":92", "1152x800x24") as display, launch_gpui(work, url, display=display, env=here) as app:
                    in_app(app, there, here)
