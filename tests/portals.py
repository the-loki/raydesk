"""Consent, denial and reconnect on private GNOME and Plasma Wayland displays."""
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import time

from playwright.sync_api import expect, sync_playwright

from browser_page import (
    close_session_menu,
    exchange_clipboard,
    exchange_files,
    open_session_menu,
    open_session_popover,
    pixel,
    sign_in_here,
)
from harness import ART, host, process, register_host_code, server, wait_for
from portal_dialog import choose, desktop, xdo


with tempfile.TemporaryDirectory() as tmp, sync_playwright() as pw:
    work = Path(tmp)
    log = work / "events"
    with server(work) as url, process(sys.executable, "tests/wayland_surface.py", log,
                                      env={"GDK_BACKEND": "wayland"}):
        wait_for(log.exists)
        if desktop == "GNOME":
            time.sleep(.5)
            xdo("mousemove", 520, 507, "key", "Escape")
            time.sleep(.6)
        with host(work, url, register_host_code(url)):
            browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True,
                env={k:v for k,v in os.environ.items() if k != "WAYLAND_DISPLAY"})
            try:
                page = browser.new_page(permissions=["clipboard-read", "clipboard-write"])
                page.goto(url)
                sign_in_here(page)
                connect = page.locator("article.machine").get_by_role("button", name="连接", exact=True).first
                disconnect = page.get_by_role("button", name="断开", exact=True)
                video = page.locator("video")
                connect.click(timeout=12000)
                choose(False)
                expect(page.locator("#session")).to_be_hidden(timeout=5000)
                assert log.read_text().strip() == "start"
                print(desktop, "denial closed the session")
                # The host is offline for a moment. The page then offers it again.
                time.sleep(3)
                page.reload()
                connect.click(timeout=12000)
                choose(True)
                pixel(page, 2)
                assert video.evaluate("v=>[v.videoWidth,v.videoHeight]") == [1024, 768]
                video.click()
                pixel(page, 1)
                page.keyboard.press("x")
                pixel(page, 0)
                page.keyboard.press("Shift+a")
                wait_for(lambda: "key A" in log.read_text(), 3)
                assert "click 512 38" in log.read_text(), log.read_text()
                print(desktop, "authorized 1024x768 video, pointer and keyboard passed.")
                page.screenshot(path=ART / f"{desktop}-session.png")
                exchange_files(page, work)
                sp.run(["wl-copy", "-t", "text/plain;charset=utf-8"], input=b"file:///tmp/plain-text-only",
                       check=True, stdout=sp.DEVNULL, stderr=sp.DEVNULL)
                here = "navigator.clipboard.readText()"
                wait_for(lambda: page.evaluate(here) == "file:///tmp/plain-text-only")
                open_session_menu(page)
                disconnect.click()
                time.sleep(.7)
                connect.click(timeout=12000)
                pixel(page, 1)
                video.click()
                pixel(page, 1)
                print(desktop, "session restored with no second prompt.")
                open_session_popover(page, "clipboard")
                page.get_by_role("button", name="取回剪贴板", exact=True).click()
                expect(page.locator("#file-status")).to_have_text("已复制到本机")
                assert page.evaluate(here) == "file:///tmp/plain-text-only"
                close_session_menu(page)
                exchange_clipboard(page, work, wayland=True)
                open_session_menu(page)
                disconnect.click()
                time.sleep(1)
                offered = sp.run(["wl-paste", "--list-types"], capture_output=True, text=True, timeout=5)
                assert "text/uri-list" in offered.stdout.split(), offered
                print(desktop, "kept the clipboard after the session.")
            except BaseException:
                page.screenshot(path=ART / f"{desktop}-failed.png")
                raise
            finally:
                print(log.read_text())
                browser.close()
