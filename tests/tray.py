"""Run Raydesk from the tray: no window until one is needed, and sharing without any."""
from pathlib import Path
import json
import os
import signal
import subprocess as sp
import tempfile
import time

from playwright.sync_api import expect, sync_playwright

from browser_page import connect, connect_button, sign_in_here
from gpui_driver import GpuiDriver, MAIN_WINDOW_PATTERN, SHARING_PILL_TITLE, close_window
from harness import ART, BIN, AccountClient, process, server, wait_for
from tray_host import tray_host
from usage import named

OPEN, SHARE, QUIT = "打开 Raydesk", "共享这台电脑", "退出"


def main_window():
    try:
        return GpuiDriver().xdo("search", "--onlyvisible", "--name", MAIN_WINDOW_PATTERN)
    except sp.CalledProcessError:
        return None


def start(env, *args):
    """Start the program once more, which only talks to the one that runs already."""
    assert sp.run([BIN / "raydesk", *args], env={**os.environ, **env}, timeout=10).returncode == 0


def check_tray(work, url, page):
    env = {"HOME": str(work), "RAYDESK_SERVER": url}
    settings = work / ".config/raydesk/settings.json"
    machine = settings.with_name("machine.json")
    with tray_host() as tray, process(BIN / "raydesk", "--tray", env=env) as app:
        wait_for(lambda: tray.items, 15)
        time.sleep(1)
        assert not main_window(), "A window opened although only the tray was asked for"
        assert tray.property("Title") == "Raydesk"
        idle = tray.property("IconPixmap")
        assert idle and len(idle[0][2]) == idle[0][0] * idle[0][1] * 4
        tray.save_icon(ART / "tray-idle.png")
        assert {OPEN, QUIT} <= set(tray.menu())
        wait_for(lambda: SHARE in tray.menu(), 10)

        tray.activate()
        drv = GpuiDriver()
        drv.wait_main_window(app)
        drv.sign_in()
        drv.add_this_computer("Study")
        close_window(drv.wid)
        wait_for(lambda: not main_window(), 5)
        time.sleep(0.5)
        assert app.poll() is None, "Closing the window ended the program"
        print("The program started in the tray and stayed there when its window closed.")

        tray.choose(SHARE)
        expect(connect_button(page)).to_be_visible(timeout=10000)
        assert json.loads(settings.read_text())["share"]
        wait_for(lambda: tray.menu()[SHARE]["toggle-state"] == 1, 5)
        assert tray.property("IconPixmap") != idle, "The icon does not show that this machine is shared"
        tray.save_icon(ART / "tray-shared.png")
        assert not drv.find_aux_window(SHARING_PILL_TITLE), "Idle sharing covers the desktop"
        connect(page)
        page.wait_for_function("() => document.querySelector('video').videoWidth === 1152", timeout=8000)
        drv.wait_aux_window(SHARING_PILL_TITLE, timeout=5)
        wait_for(lambda: any("alice" in label for label in tray.menu()), 5)
        tray.save_icon(ART / "tray-controlled.png")
        assert not main_window()
        tray.choose(SHARE)
        expect(page.locator("#session")).to_be_hidden(timeout=5000)
        drv.wait_aux_closed(SHARING_PILL_TITLE)
        assert not json.loads(settings.read_text())["share"]
        print("Sharing was started, used, shown and stopped without the main window.")

        start(env, "--tray")
        time.sleep(0.5)
        assert not main_window(), "A second start in the tray opened a window"
        start(env)
        drv = GpuiDriver()
        drv.wait_main_window(app)
        wait_for(drv.is_signed_in, 5)
        assert len(tray.items) == 1
        print("A second start opened the window of the running program, still signed in.")

        # The answer to what was asked last comes while no window is open, and still counts.
        tray.choose(SHARE)
        wait_for(lambda: tray.menu()[SHARE]["toggle-state"] == 1, 5)
        number = json.loads(machine.read_text())["enrollment"]["id"]
        drv.leave_organization()
        (broker,) = named("raydesk-server")
        os.kill(broker, signal.SIGSTOP)
        try:
            drv.confirm_removal()
            close_window(drv.wid)
            wait_for(lambda: not main_window(), 5)
        finally:
            os.kill(broker, signal.SIGCONT)
        wait_for(lambda: machine.exists() and json.loads(machine.read_text())["enrollment"]["id"] != number, 8)
        wait_for(lambda: tray.menu()[SHARE]["toggle-state"] == 1, 5)
        print("The machine left its organization while the window closed, and is shared again.")

        tray.choose(QUIT)
        assert app.wait(5) == 0


def check_without_tray(work, url):
    env = {"HOME": str(work), "RAYDESK_SERVER": url}
    with process(BIN / "raydesk", "--tray", env=env) as app:
        time.sleep(2)
        assert app.poll() is None and not main_window()
        start(env)
        drv = GpuiDriver()
        drv.wait_main_window(app)
        close_window(drv.wid)
        assert app.wait(5) == 0
        print("Without a tray, closing the window ended the program.")


def check_stop(work, url):
    """A service manager stops the program, which still puts everything back in order."""
    env = {"HOME": str(work), "RAYDESK_SERVER": url}
    with process(BIN / "raydesk", "--tray", env=env) as app:
        time.sleep(1)
        app.terminate()
        assert app.wait(5) == 0
        print("The program ended in good order when the system asked it to.")


with tempfile.TemporaryDirectory() as folder, sync_playwright() as pw:
    work = Path(folder)
    with server(work) as url:
        AccountClient.register(url)
        browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
        page = browser.new_page()
        page.goto(url)
        sign_in_here(page)
        check_tray(work, url, page)
        check_without_tray(work, url)
        check_stop(work, url)
        browser.close()
