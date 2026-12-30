"""Run Raydesk from the tray: no window until one is needed, and sharing without any."""
from pathlib import Path
import json
import os
import subprocess as sp
import tempfile
import time

from playwright.sync_api import expect, sync_playwright

from gpui_driver import CONSENT_CARD_TITLE, GpuiDriver, MAIN_WINDOW_PATTERN, SHARING_PILL_TITLE, close_window
from harness import ART, BIN, AccountClient, DEFAULT_PASSWORD, process, server, wait_for
from tray_host import tray_host

OPEN, SHARE, QUIT = "打开 Raydesk", "共享本机", "退出"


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
    connect = page.get_by_role("button", name="连接", exact=True).first
    settings = work / ".config/raydesk/settings.json"
    with tray_host() as tray, process(BIN / "raydesk", "--tray", env=env) as app:
        wait_for(lambda: tray.items, 15)
        time.sleep(1)
        assert not main_window(), "A window opened although only the tray was asked for"
        assert tray.property("Title") == "Raydesk"
        idle = tray.property("IconPixmap")
        assert idle and len(idle[0][2]) == idle[0][0] * idle[0][1] * 4
        tray.save_icon(ART / "tray-idle.png")
        assert {OPEN, QUIT} <= set(tray.menu()) and SHARE not in tray.menu()

        tray.activate()
        drv = GpuiDriver()
        drv.wait_main_window(app)
        wait_for(drv.is_signed_out, 15)
        drv.login_keyboard()
        wait_for(drv.is_signed_in, 15)
        drv.switch_rail_tab("sharing")
        drv.enroll_local_host("Study")
        wait_for((work / ".config/raydesk/machine.json").exists, 15)
        wait_for(lambda: SHARE in tray.menu(), 5)
        close_window(drv.wid)
        wait_for(lambda: not main_window(), 5)
        time.sleep(0.5)
        assert app.poll() is None, "Closing the window ended the program"
        print("The program started in the tray and stayed there when its window closed.")

        tray.choose(SHARE)
        expect(connect).to_be_enabled(timeout=10000)
        assert json.loads(settings.read_text())["share"]
        wait_for(lambda: tray.menu()[SHARE]["toggle-state"] == 1, 5)
        assert tray.property("IconPixmap") != idle, "The icon does not show that this machine is shared"
        tray.save_icon(ART / "tray-shared.png")
        assert not drv.find_aux_window(SHARING_PILL_TITLE), "Idle sharing covers the desktop"
        connect.click()
        card = drv.wait_aux_window(CONSENT_CARD_TITLE, timeout=5)
        time.sleep(0.4)
        drv.approve_consent(consent_wid=card)
        page.wait_for_function("() => document.querySelector('video').videoWidth === 1152", timeout=8000)
        drv.wait_aux_window(SHARING_PILL_TITLE, timeout=5)
        wait_for(lambda: any("alice" in label for label in tray.menu()), 5)
        tray.save_icon(ART / "tray-controlled.png")
        assert not main_window()
        tray.choose(SHARE)
        expect(page.locator("#session")).to_be_hidden(timeout=5000)
        drv.wait_aux_closed(SHARING_PILL_TITLE)
        assert not json.loads(settings.read_text())["share"]
        print("Sharing was started, approved, shown and stopped without the main window.")

        start(env, "--tray")
        time.sleep(0.5)
        assert not main_window(), "A second start in the tray opened a window"
        start(env)
        drv = GpuiDriver()
        drv.wait_main_window(app)
        wait_for(drv.is_signed_in, 5)
        assert len(tray.items) == 1
        print("A second start opened the window of the running program, still signed in.")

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


with tempfile.TemporaryDirectory() as folder, sync_playwright() as pw:
    work = Path(folder)
    with server(work) as url:
        AccountClient.register(url)
        browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
        page = browser.new_page()
        page.goto(url)
        page.get_by_label("用户名", exact=True).fill("alice")
        page.get_by_label("密码", exact=True).fill(DEFAULT_PASSWORD)
        page.keyboard.press("Enter")
        check_tray(work, url, page)
        check_without_tray(work, url)
        browser.close()
