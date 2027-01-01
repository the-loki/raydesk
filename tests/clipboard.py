"""What people copy and paste, and what goes wrong with it, between two X11 desktops.

Nobody uses the menu here: what was copied there arrives by itself, and what was copied here goes
with the return to the window. With --web, Chromium controls the other desktop instead of the program."""
from contextlib import contextmanager
from io import BytesIO
import os
from pathlib import Path
import signal
import subprocess as sp
import sys
import tempfile
import time
from urllib.parse import unquote, urlsplit

import numpy as np
from PIL import Image

from harness import ART, host, network, process, register_host_code, server, wait_for, x11_display

HERE, THERE = ":92", ":91"
TEXT = "UTF8_STRING"
FILES = "text/uri-list"
FILE_MANAGERS = ["x-special/gnome-copied-files", "x-special/mate-copied-files"]
SECRET = "x-kde-passwordManagerHint"
CELLS = "名称\t数量\n苹果\t3\n".encode()
TEXT_LIMIT = 1024 * 1024


def put(display, kind, data):
    sp.run(["xclip", "-display", display, "-selection", "clipboard", "-in", "-target", kind],
           input=data, check=True, stdout=sp.DEVNULL, stderr=sp.DEVNULL)


def get(display, kind):
    def ask(target):
        command = ["timeout", "5", "xclip", "-display", display, "-selection", "clipboard", "-out"]
        found = sp.run([*command, "-target", target], stdout=sp.PIPE, stderr=sp.DEVNULL)
        return found.stdout if found.returncode == 0 else None

    # As an owner, this tool answers every request with what it has.
    offered = ask("TARGETS")
    if kind == "TARGETS" or not offered:
        return offered
    return ask(kind) if kind in offered.decode().split() else None


@contextmanager
def application(work, display, formats, pause=0.0):
    """An application that offers what was copied in it in several formats."""
    with tempfile.TemporaryDirectory(dir=work) as directory:
        files = []
        for n, (kind, data) in enumerate(formats.items()):
            file = Path(directory) / str(n)
            file.write_bytes(data)
            files.append(f"{kind}={file}")
        with process(sys.executable, "tests/clipboard_owner.py", display, "--pause", str(pause),
                     *files, stdout=sp.PIPE) as owner:
            assert owner.stdout.readline() == b"ready\n"
            yield owner


def picture(width, height, seed):
    """Noise, which no compression makes smaller."""
    pixels = np.random.default_rng(seed).integers(0, 256, (height, width, 3), dtype="uint8")
    out = BytesIO()
    Image.fromarray(pixels).save(out, "PNG", compress_level=1)
    return out.getvalue()


def shows(display, png):
    found = get(display, "image/png")
    if not found:
        return False
    a, b = (Image.open(BytesIO(data)).convert("RGB") for data in (found, png))
    return a.size == b.size and a.tobytes() == b.tobytes()


def on_both_sides(text):
    put(THERE, TEXT, text)
    wait_for(lambda: get(HERE, TEXT) == text, 3)


def uri_list(paths):
    return "".join(path.as_uri() + "\r\n" for path in paths).encode()


class Session:
    """The editor on the other desktop, and what both kinds of controllers have in common."""

    def __init__(self, work, endpoint):
        self.work, self.endpoint = work, endpoint

    def text(self):
        return (self.work / "text").read_bytes()

    def start_over(self):
        # People leave the window to copy something here, which also ends a copy on the other side.
        self.refocus()
        (self.work / "clear").touch()
        wait_for(lambda: not (self.work / "clear").exists() and self.text() == b"", 3)

    def keys(self, *args):
        sp.run(["xdotool", *args], env={**os.environ, "DISPLAY": HERE}, check=True)

    def paste(self, shortcut="ctrl+v"):
        self.keys("key", shortcut)

    @contextmanager
    def slow_network(self):
        self.endpoint.send_signal(signal.SIGSTOP)
        try:
            yield
            time.sleep(0.3)
        finally:
            self.endpoint.send_signal(signal.SIGCONT)


class Desktop(Session):
    def __init__(self, work, endpoint, drv):
        super().__init__(work, endpoint)
        self.drv, self.push, self.pull = drv, drv.push_clipboard, drv.pull_clipboard

    def refocus(self):
        self.keys("windowfocus", "1")
        time.sleep(0.1)
        self.keys("windowfocus", "--sync", self.drv.wid)
        time.sleep(0.1)

    def disconnect(self):
        self.drv.disconnect_shortcut()
        wait_for(self.drv.hub_is_visible, 5)

    def screenshot(self, path):
        self.drv.capture(path)


class Web(Session):
    def __init__(self, work, endpoint, page):
        super().__init__(work, endpoint)
        self.page = page

    def command(self, name):
        from browser_page import close_session_menu, open_session_popover

        open_session_popover(self.page, "clipboard")
        self.page.get_by_role("button", name=name, exact=True).click()
        self.page.wait_for_timeout(200)
        close_session_menu(self.page)
        self.page.locator("video").focus()

    def push(self):
        self.command("发送到对方")

    def pull(self):
        self.command("从对方取回")

    def refocus(self):
        self.page.locator("video").blur()
        self.page.locator("video").focus()

    def disconnect(self):
        from browser_page import open_session_menu

        open_session_menu(self.page)
        self.page.get_by_role("button", name="断开连接", exact=True).click()
        self.page.locator("#session").wait_for(state="hidden")

    def screenshot(self, path):
        self.page.screenshot(path=path)


def whatever_is_copied_is_on_both_sides(s):
    for n in range(3):
        for source, target in ((HERE, THERE), (THERE, HERE)):
            text = f"复制 {n} {source}".encode()
            with application(s.work, source, {TEXT: text}) as owner:
                if source == HERE:
                    s.refocus()
                wait_for(lambda: get(target, TEXT) == text, 3)
                time.sleep(0.5)
                # It did not come back from the other side.
                assert owner.poll() is None
                s.refocus()
                time.sleep(0.3)
                assert owner.poll() is None


def the_same_text_copied_again_counts(s):
    on_both_sides(b"again")
    put(HERE, TEXT, b"something else")
    time.sleep(1.2)
    on_both_sides(b"again")


def the_newest_copy_is_pasted(s):
    put(HERE, TEXT, b"from here ")
    s.start_over()
    s.paste()
    # Copied with the mouse, so no shortcut tells about it.
    wait_for(lambda: s.text() == b"from here ", 5)
    put(THERE, TEXT, b"from there ")
    s.paste()
    wait_for(lambda: s.text() == b"from here from there ", 5)
    wait_for(lambda: get(HERE, TEXT) == b"from there ", 3)
    s.refocus()
    s.paste()
    wait_for(lambda: s.text() == b"from here from there from there ", 5)


def passwords_stay_where_they_are(s):
    put(HERE, TEXT, b"no secret")
    s.start_over()
    wait_for(lambda: get(THERE, TEXT) == b"no secret", 3)
    with application(s.work, THERE, {TEXT: b"remote password", SECRET: b"secret"}):
        time.sleep(0.8)
        assert get(HERE, TEXT) == b"no secret"
        s.paste()
        wait_for(lambda: s.text() == b"remote password", 3)
    on_both_sides(b"public")
    with application(s.work, HERE, {TEXT: b"local password", SECRET: b"secret"}):
        s.start_over()
        time.sleep(0.8)
        # A page cannot see the mark, but its user allowed the browser to read everything.
        if isinstance(s, Desktop):
            assert get(THERE, TEXT) == b"public"
        s.paste()
        wait_for(lambda: s.text() == b"local password", 3)


def an_emptied_clipboard_gets_the_contents_here(s):
    s.start_over()
    on_both_sides(b"old")
    with application(s.work, THERE, {TEXT: b"its owner quits"}):
        wait_for(lambda: get(HERE, TEXT) == b"its owner quits", 3)
    time.sleep(0.3)
    assert not get(THERE, TEXT)
    s.paste()
    wait_for(lambda: s.text() == b"its owner quits", 3)


def cells_arrive_as_text(s):
    offer = {"text/html": b"<table></table>", TEXT: CELLS, "text/plain;charset=utf-8": CELLS,
             "image/png": picture(40, 30, 1)}
    for source, target in ((HERE, THERE), (THERE, HERE)):
        on_both_sides(b"old")
        with application(s.work, source, offer):
            s.start_over()
            wait_for(lambda: get(target, TEXT) == CELLS, 5)
            s.paste()
            wait_for(lambda: s.text() == CELLS, 5)


def copied_pictures_stay_pictures(s):
    png = picture(60, 40, 2)
    for source, target in ((HERE, THERE), (THERE, HERE)):
        on_both_sides(b"old")
        with application(s.work, source, {"text/html": b"<img>", "image/png": png}) as owner:
            s.refocus()
            wait_for(lambda: shows(target, png), 5)
            s.refocus()
            time.sleep(0.5)
            assert owner.poll() is None


def every_offered_format_is_served(s):
    text = "每种格式 ½".encode()
    put(HERE, TEXT, text)
    s.refocus()
    wait_for(lambda: get(THERE, TEXT) == text, 5)
    offered = get(THERE, "TARGETS").decode().split()
    assert {"text/plain", "text/plain;charset=utf-8"} <= {*offered}, offered
    for kind in offered:
        assert kind == "TARGETS" or get(THERE, kind) == text, kind


def large_pictures_and_slow_applications(s):
    for n, (source, target) in enumerate(((HERE, THERE), (THERE, HERE))):
        large = picture(2000, 2000, 3 + n)
        assert len(large) > 11 << 20
        put(source, "image/png", large)
        s.refocus()
        wait_for(lambda: shows(target, large), 20, 0.3)
        png = picture(700, 500, 5 + n)
        with application(s.work, source, {"image/png": png}, pause=0.03):
            s.refocus()
            wait_for(lambda: shows(target, png), 8)


def an_application_that_hangs_only_costs_seconds(s):
    with application(s.work, THERE, {TEXT: b"never"}) as owner:
        owner.send_signal(signal.SIGSTOP)
        try:
            s.start_over()
            s.keys("key", "t")
            wait_for(lambda: s.text() == b"t", 3)
            time.sleep(4)
            put(HERE, TEXT, b" and on")
            s.refocus()
            s.paste()
            wait_for(lambda: s.text() == b"t and on", 6)
        finally:
            owner.send_signal(signal.SIGCONT)


def quick_keys_keep_their_order(s):
    s.start_over()
    # It only sets out with the paste.
    put(HERE, TEXT, b"abc ")
    with s.slow_network():
        s.keys("keydown", "ctrl", "key", "--delay", "60", "v", "v", "v", "keyup", "ctrl",
               "key", "Return")
    wait_for(lambda: s.text() == b"abc abc abc \n", 5)
    s.start_over()
    s.keys("keydown", "ctrl", "key", "--delay", "60", "v", "v", "v", "keyup", "ctrl", "key", "x")
    wait_for(lambda: s.text() == b"abc abc abc x", 5)


def a_held_modifier_counts_after_a_paste(s):
    s.start_over()
    put(HERE, TEXT, b"held")
    with s.slow_network():
        # Select everything and cut it.
        s.keys("keydown", "ctrl", "key", "--delay", "60", "v", "slash", "x", "keyup", "ctrl")
    # The editor ends what it cuts with a new line, which tells it from what was sent there.
    wait_for(lambda: get(THERE, TEXT) == b"held\n" and s.text() == b"", 5)


def terminals_paste_local_contents(s):
    on_both_sides(b"old")
    s.start_over()
    put(HERE, TEXT, b"for a terminal")
    s.paste("ctrl+shift+v")
    wait_for(lambda: get(THERE, TEXT) == b"for a terminal", 5)


def refused_contents_change_nothing(s):
    on_both_sides(b"kept")
    folder = s.work / "文件夹"
    folder.mkdir()
    for kind, data in ((TEXT, b"x" * (TEXT_LIMIT + 1)), (FILES, uri_list([folder]))):
        put(HERE, kind, data)
        s.refocus()
        s.push()
        time.sleep(0.8)
        assert get(THERE, TEXT) == b"kept"
    text = ("中文 abc\n" * 90000).encode()[: TEXT_LIMIT // 2]
    put(HERE, TEXT, text.decode(errors="ignore").encode())
    s.refocus()
    wait_for(lambda: get(THERE, TEXT) == get(HERE, TEXT), 8)


def files_keep_their_names_and_contents(s):
    folder = s.work / "源 目录 #1%"
    folder.mkdir()
    names = ["百分 100%.txt", "井 #2;x.txt", "引号'a.txt", "方括号[1].txt", "é e\u0301.txt", "空.bin"]
    files = [folder / name for name in names]
    for file in files:
        file.write_bytes(b"" if file.suffix == ".bin" else file.name.encode() * 3000)

    def arrived(target):
        wait_for(lambda: FILE_MANAGERS[0] in (get(target, "TARGETS") or b"").decode(), 8)
        places = get(target, FILES).decode().splitlines()
        for kind in FILE_MANAGERS:
            assert get(target, kind).decode().splitlines() == ["copy", *places], kind
        copies = [Path(unquote(urlsplit(place).path)) for place in places]
        for file, copy in zip(files, copies, strict=True):
            assert (copy.name, copy.read_bytes()) == (file.name, file.read_bytes())
        return {copy.parent for copy in copies}

    on_both_sides(b"before")
    put(HERE, FILES, uri_list(files))
    s.refocus()
    time.sleep(0.5)
    # Each time leaves copies there, so files only go when they are pasted.
    assert FILES not in get(THERE, "TARGETS").decode()
    s.paste()
    assert arrived(THERE) == {s.work / "inbox"}

    on_both_sides(b"between")
    put(THERE, FILES, uri_list(files))
    place, = arrived(HERE)
    inbox = s.work / "Raydesk"
    assert place.stat().st_mode & 0o77 == 0, oct(place.stat().st_mode)
    assert not (inbox / names[0]).exists()
    s.pull()
    wait_for(lambda: (inbox / names[-1]).exists() and arrived(HERE) == {inbox}, 8)


def the_contents_outlive_the_session(s):
    on_both_sides(b"from there")
    put(HERE, "image/png", png := picture(30, 20, 9))
    s.refocus()
    wait_for(lambda: shows(THERE, png), 5)
    put(HERE, TEXT, b"after that")
    s.disconnect()
    time.sleep(1)
    assert shows(THERE, png) and get(HERE, TEXT) == b"after that"


SITUATIONS = [
    whatever_is_copied_is_on_both_sides,
    the_same_text_copied_again_counts,
    the_newest_copy_is_pasted,
    passwords_stay_where_they_are,
    an_emptied_clipboard_gets_the_contents_here,
    cells_arrive_as_text,
    copied_pictures_stay_pictures,
    every_offered_format_is_served,
    large_pictures_and_slow_applications,
    an_application_that_hangs_only_costs_seconds,
    quick_keys_keep_their_order,
    a_held_modifier_counts_after_a_paste,
    terminals_paste_local_contents,
    refused_contents_change_nothing,
    files_keep_their_names_and_contents,
    the_contents_outlive_the_session,
]


def run(session):
    for situation in SITUATIONS:
        # A page downloads files instead.
        if situation is files_keep_their_names_and_contents and isinstance(session, Web):
            continue
        start = time.monotonic()
        try:
            situation(session)
        except BaseException:
            session.screenshot(ART / "clipboard-failed.png")
            print("The other editor has", session.text()[:200])
            raise
        name = situation.__name__.replace("_", " ")
        print(f"{name.capitalize()}. ({time.monotonic() - start:.1f} s)", flush=True)


@contextmanager
def shared_desktop(work, url, code):
    there = {"DISPLAY": THERE}
    with process(sys.executable, "tests/editor.py", work / "text", env=there):
        wait_for((work / "text").exists)
        with host(work, url, code, env=there) as endpoint:
            yield endpoint


def desktop(work, url):
    from gpui_driver import launch_gpui

    with shared_desktop(work, url, register_host_code(url)) as endpoint:
        with launch_gpui(work, url, display=HERE) as drv:
            wait_for(lambda: drv.canvas_has_channel(2), 15)
            run(Desktop(work, endpoint, drv))


def web(work, url):
    from playwright.sync_api import expect, sync_playwright

    from browser_page import enroll, pixel

    with sync_playwright() as pw:
        browser = pw.chromium.launch(
            executable_path="/usr/bin/chromium", headless=False, env={**os.environ, "DISPLAY": HERE}
        )
        try:
            allowed = ["clipboard-read", "clipboard-write"]
            page = browser.new_page(viewport={"width": 1140, "height": 700}, permissions=allowed)
            with shared_desktop(work, url, enroll(page, url)) as endpoint:
                machine = page.locator("article.machine")
                connect = machine.locator("button.tile-picture").first
                expect(connect).to_be_enabled(timeout=10000)
                connect.click()
                pixel(page, 2)
                page.locator("video").click()
                run(Web(work, endpoint, page))
        finally:
            browser.close()


def main():
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        os.environ["XDG_RUNTIME_DIR"] = tmp
        with x11_display(HERE, "1152x800x24"), x11_display(THERE, "800x600x24"):
            with network(work) as ice, server(work, ice) as url:
                (web if "--web" in sys.argv else desktop)(work, url)


if __name__ == "__main__":
    main()
