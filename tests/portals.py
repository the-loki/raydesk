"""Consent, denial and reconnect on private GNOME and Plasma Wayland displays."""
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import time

from PIL import ImageGrab
from browser import ART, exchange_clipboard, exchange_files, expect, host, process, server, pixel, wait_for, sync_playwright
from native import register

desktop = os.environ["XDG_CURRENT_DESKTOP"]
display = os.environ["TEST_DISPLAY"]


def xdo(*args):
    sp.run(["xdotool", *map(str, args)], check=True, env={**os.environ, "DISPLAY": display})


def choose(allow):
    if desktop == "KDE":
        import pyatspi as spi
        label = "Share" if allow else "Cancel"

        def dialog_button():
            return spi.findDescendant(spi.Registry.getDesktop(0),
                lambda a: a.name == label and a.getRole() == spi.ROLE_PUSH_BUTTON)
        assert wait_for(dialog_button).queryAction().doAction(0)
        return
    # The nested shell starts in overview mode. Its dialog has keyboard focus.
    def dialog():
        img = ImageGrab.grab(xdisplay=display)
        if img.getpixel((258, 208))[0] > 220 and img.getpixel((770, 163))[0] < 120:
            return img
    wait_for(dialog).save(ART / "gnome-consent.png")
    time.sleep(.35)
    if allow:
        xdo("key", "Tab", "space", "sleep", .3, "key", "shift+Tab", "shift+Tab", "space")
    else:
        xdo("key", "Escape")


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
        with host(work, url, register(url)):
            browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True,
                env={k:v for k,v in os.environ.items() if k != "WAYLAND_DISPLAY"})
            try:
                page = browser.new_page(permissions=["clipboard-read", "clipboard-write"])
                page.goto(url)
                page.get_by_label("用户名", exact=True).fill("alice")
                page.get_by_label("密码", exact=True).fill("test-passphrase-long")
                page.get_by_role("button", name="登录", exact=True).click()
                connect = page.get_by_role("button", name="连接", exact=True).first
                disconnect = page.get_by_role("button", name="断开", exact=True)
                video = page.locator("video")
                connect.click(timeout=12000)
                choose(False)
                expect(page.locator("#session")).to_be_hidden(timeout=5000)
                assert log.read_text().strip() == "start"
                print(desktop, "denial closed the session")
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
                disconnect.click()
                time.sleep(.7)
                connect.click(timeout=12000)
                pixel(page, 1)
                video.click()
                pixel(page, 1)
                print(desktop, "session restored with no second prompt.")
                page.get_by_role("button", name="剪贴板", exact=True).click()
                page.get_by_role("button", name="取回到本机", exact=True).click()
                expect(page.locator("#file-status")).to_have_text("已复制到本机")
                assert page.evaluate("navigator.clipboard.readText()") == "file:///tmp/plain-text-only"
                page.get_by_role("button", name="关闭工具面板").click()
                exchange_clipboard(page, work, wayland=True)
                disconnect.click()
            finally:
                print(log.read_text())
                browser.close()
