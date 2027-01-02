"""Share a machine from its window and enter it from browsers with and without an account."""
from pathlib import Path
import json
import tempfile
import time

from playwright.sync_api import expect, sync_playwright

from browser_page import connect, dial, sign_in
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

WRONG = "密码不对"
PASSWORD = "correct horse battery"
DAY = 24 * 60 * 60


def open_window(proc):
    drv = GpuiDriver()
    drv.wait_main_window(proc, timeout=20)
    return drv


def shown(page):
    page.wait_for_function("() => document.querySelector('video').videoWidth === 1152", timeout=8000)


def disconnect(page):
    direct = page.get_by_role("button", name="断开连接", exact=True)
    if not (direct.count() and direct.first.is_visible()):
        page.get_by_role("button", name="会话菜单", exact=True).click()
    direct.first.click()
    expect(page.locator("#session")).to_be_hidden(timeout=5000)


def enter(page, number, password):
    dial(page, number, password)
    shown(page)
    disconnect(page)


def refused(page, number, password):
    dial(page, number, password)
    expect(page.get_by_text(WRONG)).to_be_visible(timeout=8000)
    expect(page.locator("#session")).to_be_hidden()


with tempfile.TemporaryDirectory() as temp, sync_playwright() as pw:
    work = Path(temp)
    machine = work / ".config" / "raydesk" / "machine.json"
    settings = machine.with_name("settings.json")
    autostart = work / ".config" / "autostart" / "org.raydesk.Raydesk.desktop"
    enrollment = lambda: json.loads(machine.read_text())["enrollment"]
    remembered = lambda key: json.loads(settings.read_text()).get(key)
    env = {"HOME": str(work), "XDG_CONFIG_HOME": str(work / ".config")}
    host_log = work / "host.log"

    def program():
        return process(BIN / "raydesk", env=env, stderr=host_log.open("w"))

    with server(work) as url:
        browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
        stranger = browser.new_page()
        stranger.goto(url)

        with program() as proc:
            drv = open_window(proc)
            time.sleep(1)
            drv.save_native_screenshot("first-start")
            drv.xdo("type", url)
            drv.xdo("key", "Return")
            wait_for(machine.exists, 15)
            wait_for(drv.is_ready, 5)
            number = str(enrollment()["id"])
            assert enrollment()["organization"] == ""
            assert machine.stat().st_mode & 0o077 == settings.stat().st_mode & 0o077 == 0
            print("The machine got a number from the server without an account.")

            drv.select_sharing_fps(120)
            drv.save_native_screenshot("high-rate")
            drv.toggle_sharing(pause=0)
            drv.wait_aux_window(SHARING_PILL_TITLE, SHARING_PILL_SIZE, timeout=5)
            assert drv.own_number() == number
            random = drv.random_password()
            drv.paste_address()
            time.sleep(0.5)
            drv.save_native_screenshot("own-invitation")
            assert drv.modal_scrim_is_clear(), "This machine was about to control itself"
            dial(stranger, number, random)
            shown(stranger)
            assert "1152x800 120fps" in host_log.read_text(), "High frame rate was not applied"
            time.sleep(0.4)
            drv.save_native_screenshot("sharing")
            stranger.screenshot(path=ART / "browser-controls-gpui.png")
            disconnect(stranger)
            enter(stranger, number, random)
            refused(stranger, number, "00000000")
            assert drv.random_password() == random
            drv.save_native_screenshot("random")
            print("Someone without an account entered repeatedly with the number and the password.")

            drv.click_side("renew-random")
            renewed = drv.random_password()
            assert renewed != random
            refused(stranger, number, random)
            enter(stranger, number, renewed)
            print("The renewed password replaced the old one.")

            assert not remembered("password_on")
            drv.choose_password("short")
            time.sleep(0.4)
            drv.save_native_screenshot("password-short")
            assert not remembered("password_on")
            drv.xdo("key", "ctrl+a")
            drv.xdo("type", PASSWORD)
            drv.xdo("key", "Return")
            wait_for(lambda: remembered("password_on"), 5)
            drv.wait_modal_closed()
            assert PASSWORD not in settings.read_text()
            wait_for(lambda: drv.setting_is_on("password"), 3)
            drv.save_native_screenshot("password")
            enter(stranger, number, PASSWORD)
            enter(stranger, number, renewed)
            print("The permanent password worked beside the random one once it was switched on.")

            # The page hides the random password and locks the switches until the caller is gone.
            assert drv.random_password() == renewed
            drv.click_setting("password")
            wait_for(lambda: not remembered("password_on"), 5)
            refused(stranger, number, PASSWORD)
            drv.click_setting("password")
            wait_for(lambda: remembered("password_on"), 5)
            enter(stranger, number, PASSWORD)
            print("The switch kept the permanent password while it was off.")

            drv.click_setting("each-use")
            enter(stranger, number, PASSWORD)
            assert drv.random_password() == renewed, "The permanent password used up the random one"
            enter(stranger, number, renewed)
            once = wait_for(lambda: (now := drv.random_password()) != renewed and now)
            refused(stranger, number, renewed)
            assert remembered("single_use") and remembered("random") is None
            drv.save_native_screenshot("single-use")
            drv.click_setting("daily")
            assert remembered("random")["digits"] == once
            print("With the single use option each random password worked once.")

        kept = json.loads(settings.read_text())
        kept["random"]["since"]["secs_since_epoch"] = int(time.time()) - DAY + 30
        settings.write_text(json.dumps(kept))

        # The program ended while sharing, so it shares again before anyone opens its window.
        with program() as proc:
            drv = open_window(proc)
            drv.wait_aux_window(SHARING_PILL_TITLE, SHARING_PILL_SIZE, timeout=5)
            time.sleep(0.4)
            enter(stranger, number, once)
            enter(stranger, number, PASSWORD)
            assert "1152x800 120fps" in host_log.read_text(), "The frame rate was not remembered"
            assert drv.own_number() == number
            print("The switches, the number and the passwords were remembered by the program.")

            drv.choose_password("another horse battery", "change-password")
            drv.wait_modal_closed()
            refused(stranger, number, PASSWORD)
            enter(stranger, number, "another horse battery")
            print("The changed permanent password replaced the old one.")

            wait_for(lambda: remembered("random")["digits"] != once, 90)
            daily = drv.random_password()
            assert remembered("random")["digits"] == daily and remembered("share")
            refused(stranger, number, once)
            print("The random password changed by itself after a day.")

            alice = AccountClient.register(url)
            AccountClient.register(url, "bobby").join_org(alice.issue_invite())
            owner, member = sign_in(browser, url), sign_in(browser, url, "bobby")
            drv.sign_in()
            drv.add_this_computer("Study")
            wait_for(lambda: enrollment()["organization"], 5)
            drv.save_native_screenshot("added")
            assert str(enrollment()["id"]) == number, "Joining the account changed the number"
            connect(owner)
            shown(owner)
            disconnect(owner)
            connect(member, daily)
            shown(member)
            print("The account entered its machine directly, a member of its organization with the password.")

            drv.toggle_sharing(pause=0)
            expect(member.locator("#session")).to_be_hidden(timeout=5000)
            drv.wait_aux_closed(SHARING_PILL_TITLE, timeout=4)
            assert not remembered("share")

            assert not autostart.exists()
            drv.click_setting("autostart")
            assert "--tray" in autostart.read_text()
            drv.save_native_screenshot("autostart")
            drv.click_setting("autostart")
            assert not autostart.exists()
            print("The program starts with the system only while that is switched on.")

        # Sharing was switched off, so it stays off until someone switches it on.
        with program() as proc:
            drv = open_window(proc)
            wait_for(drv.is_signed_in, 15)
            assert not drv.find_aux_window(SHARING_PILL_TITLE)
            drv.save_native_screenshot("remembered")
            drv.toggle_sharing(pause=0)
            drv.wait_aux_window(SHARING_PILL_TITLE, timeout=5)
            connect(owner)
            shown(owner)
            drv.click_setting("belongs")
            time.sleep(0.4)
            assert drv.modal_scrim_is_clear(), "Whoever is in control could take the machine away"
            drv.save_native_screenshot("settings-controlled")
            disconnect(owner)
            drv.toggle_sharing(pause=0)
            drv.wait_aux_closed(SHARING_PILL_TITLE, timeout=4)
            print("The program stayed signed in, and the switch went on and off again.")

            drv.leave_organization()
            drv.save_native_screenshot("leave")
            drv.confirm_removal()
            wait_for(lambda: machine.exists() and str(enrollment()["id"]) != number, 8)
            assert enrollment()["organization"] == ""
            expect(owner.get_by_text("Study", exact=True)).to_have_count(0, timeout=8000)
            print("Leaving the organization removed the device there and gave this machine a new number.")

            drv.toggle_sharing(pause=0)
            drv.wait_aux_window(SHARING_PILL_TITLE, timeout=5)
            assert remembered("login")
            (work / "other").mkdir()
            with server(work / "other") as other:
                AccountClient.register(other)
                drv.open_page("server")
                drv.xdo("key", "ctrl+a")
                drv.xdo("type", other)
                drv.open_page("home")
                drv.open_page("server")
                shown_address = drv.copy_code(lambda: drv.xdo("key", "ctrl+a", "ctrl+c"), r"https?://[^/\s]+")
                assert shown_address == url, "An address that was never saved looks like the connected one"
                drv.xdo("key", "ctrl+a")
                drv.xdo("type", other)
                time.sleep(0.4)
                drv.save_native_screenshot("other-server")
                drv.xdo("key", "Return")
                wait_for(lambda: machine.exists() and json.loads(machine.read_text())["server"] == other, 8)
                drv.wait_aux_closed(SHARING_PILL_TITLE, timeout=4)
                assert remembered("server") == other
                assert not remembered("share") and remembered("login") is None
                # The form is empty: what was typed for one server never goes to another.
                drv.open_page("account")
                drv.save_native_screenshot("other-sign-in")
                drv.click_form("submit", pause=2)
                assert remembered("login") is None, "The password went to the other server"
            print("Another server got a new number, but neither the login nor a shared machine.")
        browser.close()
