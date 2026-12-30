"""Share a machine from its window and enter it from browsers of two accounts."""
from pathlib import Path
import json
import tempfile
import time

from playwright.sync_api import expect, sync_playwright

from browser_page import connect, sign_in
from gpui_driver import GpuiDriver, SHARING_PILL_TITLE
from gpui_geometry import SHARING_PILL_SIZE
from harness import (
    ART,
    AccountClient,
    BIN,
    process,
    server,
    wait_for,
)

PASSWORD = "correct horse"


def open_sharing_page(proc):
    drv = GpuiDriver()
    drv.wait_main_window(proc, timeout=20)
    wait_for(drv.is_signed_out, 15)
    drv.login_keyboard()
    wait_for(drv.is_signed_in, 15)
    drv.switch_rail_tab("sharing")
    return drv


def shown(page):
    page.wait_for_function("() => document.querySelector('video').videoWidth === 1152", timeout=8000)


def disconnect(page):
    direct = page.get_by_role("button", name="断开", exact=True)
    if not (direct.count() and direct.first.is_visible()):
        page.get_by_role("button", name="会话菜单", exact=True).click()
    direct.first.click()
    expect(page.locator("#session")).to_be_hidden(timeout=5000)


def refused(page, secret):
    connect(page, secret)
    expect(page.get_by_text("连接密码或连接码不正确")).to_be_visible(timeout=8000)
    expect(page.locator("#session")).to_be_hidden()
    expect(page.get_by_text("连接密码或连接码不正确")).to_be_hidden(timeout=12000)


def stop(drv):
    drv.xdo("windowfocus", "--sync", drv.wid)
    drv.xdo("key", "Escape")
    drv.wait_aux_closed(SHARING_PILL_TITLE, timeout=4)


with tempfile.TemporaryDirectory() as temp, sync_playwright() as pw:
    work = Path(temp)
    machine = work / ".config" / "raydesk" / "machine.json"
    settings = machine.with_name("settings.json")
    remembered = lambda key: json.loads(settings.read_text()).get(key)
    with server(work) as url:
        alice = AccountClient.register(url)
        AccountClient.register(url, "bobby").join_org(alice.issue_invite())
        browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
        owner = sign_in(browser, url)
        guest = sign_in(browser, url, "bobby")
        env = {"HOME": str(work), "RAYDESK_SERVER": url}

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
            connect(owner)
            shown(owner)
            assert "1152x800 120fps" in host_log.read_text(), "High frame rate was not applied"
            time.sleep(0.4)
            drv.save_native_screenshot("sharing")
            owner.screenshot(path=ART / "browser-controls-gpui.png")
            drv.click_access("password")
            assert drv.modal_scrim_is_clear(), "A caller in control could change the password"
            disconnect(owner)
            print("The owner's account entered without a secret or a click on this machine.")

            code = drv.copy_connection_code()
            drv.save_native_screenshot("code")
            refused(guest, "00000000")
            connect(guest, code)
            shown(guest)
            disconnect(guest)
            assert wait_for(drv.copy_connection_code) != code
            refused(guest, code)
            print("Another account entered with the code shown here, once.")

            drv.set_access_password(PASSWORD)
            assert PASSWORD not in settings.read_text()
            drv.save_native_screenshot("password")
            for _ in range(2):
                connect(guest, PASSWORD)
                shown(guest)
                disconnect(guest)
            print("Another account entered repeatedly with the password chosen here.")

            connect(guest, PASSWORD)
            shown(guest)
            stop(drv)
            expect(guest.locator("#session")).to_be_hidden(timeout=5000)
            assert not remembered("share")

        # Sharing was switched off, so it stays off until someone switches it on.
        with host_log.open("w") as log, process(BIN / "raydesk", env=env, stderr=log) as proc:
            drv = open_sharing_page(proc)
            assert not drv.find_aux_window(SHARING_PILL_TITLE)
            drv.save_native_screenshot("remembered")
            drv.toggle_sharing(pause=0)
            drv.wait_aux_window(SHARING_PILL_TITLE, timeout=5)
            drv.toggle_sharing(pause=0)
            drv.wait_aux_closed(SHARING_PILL_TITLE, timeout=4)
            drv.toggle_sharing(pause=0)
            connect(owner)
            shown(owner)
            assert "1152x800 120fps" in host_log.read_text(), "The frame rate was not remembered"
            disconnect(owner)
            assert remembered("share")
            print("The switch went on, off and on again.")

        # The program ended while sharing, so it shares again before anyone signs in.
        with host_log.open("w") as log, process(BIN / "raydesk", env=env, stderr=log) as proc:
            drv = GpuiDriver()
            drv.wait_main_window(proc, timeout=20)
            drv.wait_aux_window(SHARING_PILL_TITLE, SHARING_PILL_SIZE, timeout=5)
            connect(owner)
            shown(owner)
            disconnect(owner)
            connect(guest, PASSWORD)
            shown(guest)
            disconnect(guest)
            print("The switch and the password were remembered by the program.")

            drv = open_sharing_page(proc)
            time.sleep(0.4)
            drv.save_native_screenshot("resumed")
            drv.set_access_password("")
            assert remembered("password") is None
            refused(guest, PASSWORD)
            print("The removed password let nobody in.")

            stop(drv)
            time.sleep(0.3)
            drv.unlink_host()
            drv.save_native_screenshot("unpair")
            drv.confirm_host_unlink()
            wait_for(lambda: not machine.exists(), 4)
            expect(owner.get_by_text("Study", exact=True)).to_have_count(0, timeout=8000)
            print("Unpair removed the device from the server and local disk.")
        browser.close()
