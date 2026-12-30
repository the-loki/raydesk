"""Start a GPUI host from a private home and connect from a headless browser."""
from pathlib import Path
import json
import tempfile
import time

from playwright.sync_api import expect, sync_playwright

from gpui_driver import CONSENT_CARD_TITLE, GpuiDriver, SHARING_PILL_TITLE
from gpui_geometry import CONSENT_CARD_SIZE, SHARING_PILL_SIZE
from harness import (
    ART,
    AccountClient,
    BIN,
    DEFAULT_PASSWORD,
    process,
    server,
    wait_for,
)


with tempfile.TemporaryDirectory() as temp, sync_playwright() as pw:
    work = Path(temp)
    machine = work / ".config" / "raydesk" / "machine.json"
    with server(work) as url:
        AccountClient.register(url)
        browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
        page = browser.new_page()
        page.goto(url)
        page.get_by_label("用户名", exact=True).fill("alice")
        page.get_by_label("密码", exact=True).fill(DEFAULT_PASSWORD)
        page.get_by_role("button", name="登录", exact=True).click()
        connect = page.get_by_role("button", name="连接", exact=True).first

        def disconnect_browser():
            direct = page.get_by_role("button", name="断开", exact=True)
            if direct.count() and direct.first.is_visible():
                direct.first.click()
                return
            page.get_by_role("button", name="会话菜单", exact=True).click()
            page.get_by_role("button", name="断开", exact=True).click()

        env = {"HOME": str(work), "RAYDESK_SERVER": url}

        def open_sharing_page(proc):
            drv = GpuiDriver()
            drv.wait_main_window(proc, timeout=20)
            wait_for(drv.is_signed_out, 15)
            drv.login_keyboard()
            wait_for(drv.is_signed_in, 15)
            drv.switch_rail_tab("sharing")
            return drv

        def shown_width():
            page.wait_for_function(
                "() => document.querySelector('video').videoWidth === 1152", timeout=8000
            )

        host_log = work / "host.log"
        with host_log.open("w") as log, process(BIN / "raydesk", env=env, stderr=log) as proc:
            drv = open_sharing_page(proc)
            drv.save_native_screenshot("pair")
            drv.enroll_local_host("Study", pause=0.7)
            wait_for(machine.exists, 15)
            drv.save_native_screenshot("paired")
            assert json.loads(machine.read_text())["enrollment"]["id"] == 1
            assert machine.stat().st_mode & 0o077 == 0
            print("The owner enrolled this machine without typing a code.")

            drv.select_sharing_fps(120, pause=0.35)
            drv.save_native_screenshot("high-rate")
            drv.start_host_sharing(pause=0)
            drv.wait_aux_window(SHARING_PILL_TITLE, SHARING_PILL_SIZE, timeout=5)
            expect(connect).to_be_enabled(timeout=10000)
            connect.click()
            consent_wid = drv.wait_aux_window(CONSENT_CARD_TITLE, CONSENT_CARD_SIZE, timeout=5)
            time.sleep(0.4)
            drv.save_native_screenshot("request")
            assert page.locator("video").evaluate("v=>v.videoWidth") == 0
            drv.decline_consent(consent_wid=consent_wid)
            drv.wait_aux_closed(CONSENT_CARD_TITLE, timeout=4)
            expect(page.locator("#session")).to_be_hidden(timeout=4000)
            print("Declining consent in GPUI closed the browser session.")

            time.sleep(0.7)
            connect.click()
            consent_wid = drv.wait_aux_window(CONSENT_CARD_TITLE, timeout=5)
            time.sleep(0.4)
            drv.approve_consent(consent_wid=consent_wid)
            drv.wait_aux_closed(CONSENT_CARD_TITLE, timeout=4)
            shown_width()
            assert "1152x800 120fps" in host_log.read_text(), "High frame rate was not applied"
            drv.save_native_screenshot("sharing")
            page.screenshot(path=ART / "browser-controls-gpui.png")
            drv.xdo("windowfocus", "--sync", drv.wid)
            drv.xdo("key", "Escape")
            drv.wait_aux_closed(SHARING_PILL_TITLE, timeout=4)
            expect(page.locator("#session")).to_be_hidden(timeout=5000)
            print("Approval shared a real desktop. Stop ended the session.")

        # Sharing was stopped, so nothing is shared until someone starts it again.
        with host_log.open("w") as log, process(BIN / "raydesk", env=env, stderr=log) as proc:
            drv = open_sharing_page(proc)
            assert not drv.find_aux_window(SHARING_PILL_TITLE)
            drv.save_native_screenshot("remembered")
            drv.toggle_unattended(pause=0.35)
            drv.start_host_sharing(pause=0)
            connect.click(timeout=12000)
            shown_width()
            assert "1152x800 120fps" in host_log.read_text(), "The frame rate was not remembered"
            disconnect_browser()

        # The program ended while sharing, so it shares again before anyone signs in.
        with host_log.open("w") as log, process(BIN / "raydesk", env=env, stderr=log) as proc:
            drv = GpuiDriver()
            drv.wait_main_window(proc, timeout=20)
            drv.wait_aux_window(SHARING_PILL_TITLE, SHARING_PILL_SIZE, timeout=5)
            connect.click(timeout=12000)
            shown_width()
            disconnect_browser()
            print("Sharing and unattended mode resumed with the program.")

            drv = open_sharing_page(proc)
            drv.xdo("key", "Escape")
            drv.wait_aux_closed(SHARING_PILL_TITLE, timeout=4)
            time.sleep(0.3)
            drv.unlink_host()
            drv.save_native_screenshot("unpair")
            drv.confirm_host_unlink()
            wait_for(lambda: not machine.exists(), 4)
            expect(page.get_by_text("Study", exact=True)).to_have_count(0, timeout=8000)
            print("Unpair removed the device from the server and local disk.")
        browser.close()
