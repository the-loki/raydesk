"""Share a machine from its window and enter it from browsers with and without an account."""
from contextlib import contextmanager
from pathlib import Path
import json
import tempfile
import time

from playwright.sync_api import expect, sync_playwright

from browser_page import connect, dial, disconnect, sign_in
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


def shown(page):
    page.wait_for_function("() => document.querySelector('video').videoWidth === 1152", timeout=8000)


class Study:
    """The computer that is shared, as its program keeps it, and somebody who calls it."""

    def __init__(self, work, url, stranger):
        self.url, self.stranger = url, stranger
        self.machine = work / ".config" / "raydesk" / "machine.json"
        self.settings = self.machine.with_name("settings.json")
        self.autostart = work / ".config" / "autostart" / "org.raydesk.Raydesk.desktop"
        self.env = {"HOME": str(work), "XDG_CONFIG_HOME": str(work / ".config")}
        self.log = work / "host.log"

    @contextmanager
    def program(self):
        """Runs the program and drives its window."""
        with self.log.open("w") as log, process(BIN / "raydesk", env=self.env, stderr=log) as proc:
            self.drv = GpuiDriver()
            self.drv.wait_main_window(proc, timeout=20)
            yield self.drv

    def enrollment(self):
        return json.loads(self.machine.read_text())["enrollment"]

    def remembered(self, key):
        return json.loads(self.settings.read_text()).get(key)

    def enter(self, password):
        dial(self.stranger, self.number, password)
        shown(self.stranger)
        disconnect(self.stranger)

    def refuse(self, password):
        dial(self.stranger, self.number, password)
        expect(self.stranger.get_by_text(WRONG)).to_be_visible(timeout=8000)
        expect(self.stranger.locator("#session")).to_be_hidden()


def check_first_start(s):
    drv = s.drv
    time.sleep(1)
    drv.save_native_screenshot("first-start")
    drv.xdo("type", s.url)
    drv.xdo("key", "Return")
    wait_for(s.machine.exists, 15)
    wait_for(drv.is_ready, 5)
    s.number = str(s.enrollment()["id"])
    assert s.enrollment()["organization"] == ""
    assert s.machine.stat().st_mode & 0o077 == s.settings.stat().st_mode & 0o077 == 0
    print("The machine got a number from the server without an account.")


def check_random_password(s):
    drv, stranger = s.drv, s.stranger
    drv.select_sharing_fps(120)
    drv.save_native_screenshot("high-rate")
    drv.toggle_sharing(pause=0)
    drv.wait_aux_window(SHARING_PILL_TITLE, SHARING_PILL_SIZE, timeout=5)
    assert drv.own_number() == s.number
    random = drv.random_password()
    drv.paste_address()
    time.sleep(0.5)
    drv.save_native_screenshot("own-invitation")
    assert drv.modal_scrim_is_clear(), "This machine was about to control itself"
    dial(stranger, s.number, random)
    shown(stranger)
    assert "1152x800 120fps" in s.log.read_text(), "High frame rate was not applied"
    time.sleep(0.4)
    drv.save_native_screenshot("sharing")
    stranger.screenshot(path=ART / "browser-controls-gpui.png")
    disconnect(stranger)
    s.enter(random)
    s.refuse("00000000")
    assert drv.random_password() == random
    drv.save_native_screenshot("random")
    print("Someone without an account entered repeatedly with the number and the password.")

    drv.click_side("renew-random")
    s.random = drv.random_password()
    assert s.random != random
    s.refuse(random)
    s.enter(s.random)
    print("The renewed password replaced the old one.")


def check_permanent_password(s):
    drv = s.drv
    assert not s.remembered("password_on")
    drv.choose_password("short")
    time.sleep(0.4)
    drv.save_native_screenshot("password-short")
    assert not s.remembered("password_on")
    drv.xdo("key", "ctrl+a")
    drv.xdo("type", PASSWORD)
    drv.xdo("key", "Return")
    wait_for(lambda: s.remembered("password_on"), 5)
    drv.wait_modal_closed()
    assert PASSWORD not in s.settings.read_text()
    wait_for(lambda: drv.setting_is_on("password"), 3)
    drv.save_native_screenshot("password")
    s.enter(PASSWORD)
    s.enter(s.random)
    print("The permanent password worked beside the random one once it was switched on.")

    # The page hides the random password and locks the switches until the caller is gone.
    assert drv.random_password() == s.random
    drv.click_setting("password")
    wait_for(lambda: not s.remembered("password_on"), 5)
    s.refuse(PASSWORD)
    drv.click_setting("password")
    wait_for(lambda: s.remembered("password_on"), 5)
    s.enter(PASSWORD)
    print("The switch kept the permanent password while it was off.")


def check_single_use(s):
    drv, used = s.drv, s.random
    drv.click_setting("each-use")
    s.enter(PASSWORD)
    assert drv.random_password() == used, "The permanent password used up the random one"
    s.enter(used)
    s.random = wait_for(lambda: (now := drv.random_password()) != used and now)
    s.refuse(used)
    assert s.remembered("single_use") and s.remembered("random") is None
    drv.save_native_screenshot("single-use")
    drv.click_setting("daily")
    assert s.remembered("random")["digits"] == s.random
    print("With the single use option each random password worked once.")


def age_random_password(s):
    """A day is nearly over when the program starts the next time."""
    kept = json.loads(s.settings.read_text())
    kept["random"]["since"]["secs_since_epoch"] = int(time.time()) - DAY + 30
    s.settings.write_text(json.dumps(kept))


def check_restart(s):
    """The program ended while sharing, so it shares again before anyone opens its window."""
    drv = s.drv
    drv.wait_aux_window(SHARING_PILL_TITLE, SHARING_PILL_SIZE, timeout=5)
    time.sleep(0.4)
    s.enter(s.random)
    s.enter(PASSWORD)
    assert "1152x800 120fps" in s.log.read_text(), "The frame rate was not remembered"
    assert drv.own_number() == s.number
    print("The switches, the number and the passwords were remembered by the program.")


def check_changed_passwords(s):
    drv, old = s.drv, s.random
    drv.choose_password("another horse battery", "change-password")
    drv.wait_modal_closed()
    s.refuse(PASSWORD)
    s.enter("another horse battery")
    print("The changed permanent password replaced the old one.")

    wait_for(lambda: s.remembered("random")["digits"] != old, 90)
    s.random = drv.random_password()
    assert s.remembered("random")["digits"] == s.random and s.remembered("share")
    s.refuse(old)
    print("The random password changed by itself after a day.")


def check_account(s, browser):
    """Returns the page of the owner, whose account the machine belongs to from then on."""
    drv = s.drv
    alice = AccountClient.register(s.url)
    AccountClient.register(s.url, "bobby").join_org(alice.issue_invite())
    owner, member = sign_in(browser, s.url), sign_in(browser, s.url, "bobby")
    drv.sign_in()
    drv.add_this_computer("Study")
    wait_for(lambda: s.enrollment()["organization"], 5)
    drv.save_native_screenshot("added")
    assert str(s.enrollment()["id"]) == s.number, "Joining the account changed the number"
    connect(owner)
    shown(owner)
    disconnect(owner)
    connect(member, s.random)
    shown(member)
    print("The account entered its machine directly, a member of its organization with the password.")

    drv.toggle_sharing(pause=0)
    expect(member.locator("#session")).to_be_hidden(timeout=5000)
    drv.wait_aux_closed(SHARING_PILL_TITLE, timeout=4)
    assert not s.remembered("share")
    return owner


def check_autostart(s):
    drv = s.drv
    assert not s.autostart.exists()
    drv.click_setting("autostart")
    assert "--tray" in s.autostart.read_text()
    drv.save_native_screenshot("autostart")
    drv.click_setting("autostart")
    assert not s.autostart.exists()
    print("The program starts with the system only while that is switched on.")


def check_switch(s, owner):
    """Sharing was switched off, so it stays off until someone switches it on."""
    drv = s.drv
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


def check_leaving(s, owner):
    drv = s.drv
    drv.leave_organization()
    drv.save_native_screenshot("leave")
    drv.confirm_removal()
    wait_for(lambda: s.machine.exists() and str(s.enrollment()["id"]) != s.number, 8)
    assert s.enrollment()["organization"] == ""
    expect(owner.get_by_text("Study", exact=True)).to_have_count(0, timeout=8000)
    print("Leaving the organization removed the device there and gave this machine a new number.")


def check_other_server(s, work):
    drv = s.drv
    drv.toggle_sharing(pause=0)
    drv.wait_aux_window(SHARING_PILL_TITLE, timeout=5)
    assert s.remembered("login")
    work.mkdir()
    with server(work) as other:
        AccountClient.register(other)
        drv.open_page("server")
        drv.xdo("key", "ctrl+a")
        drv.xdo("type", other)
        drv.open_page("home")
        drv.open_page("server")
        address = drv.copy_code(lambda: drv.xdo("key", "ctrl+a", "ctrl+c"), r"https?://[^/\s]+")
        assert address == s.url, "An address that was never saved looks like the connected one"
        drv.xdo("key", "ctrl+a")
        drv.xdo("type", other)
        time.sleep(0.4)
        drv.save_native_screenshot("other-server")
        drv.xdo("key", "Return")
        wait_for(lambda: s.machine.exists() and json.loads(s.machine.read_text())["server"] == other, 8)
        drv.wait_aux_closed(SHARING_PILL_TITLE, timeout=4)
        assert s.remembered("server") == other
        assert not s.remembered("share") and s.remembered("login") is None
        # The form is empty: what was typed for one server never goes to another.
        drv.open_page("account")
        drv.save_native_screenshot("other-sign-in")
        drv.click_form("submit", pause=2)
        assert s.remembered("login") is None, "The password went to the other server"
    print("Another server got a new number, but neither the login nor a shared machine.")


def main():
    with tempfile.TemporaryDirectory() as temp, sync_playwright() as pw, server(temp) as url:
        work = Path(temp)
        browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
        stranger = browser.new_page()
        stranger.goto(url)
        s = Study(work, url, stranger)
        with s.program():
            check_first_start(s)
            check_random_password(s)
            check_permanent_password(s)
            check_single_use(s)
        age_random_password(s)
        with s.program():
            check_restart(s)
            check_changed_passwords(s)
            owner = check_account(s, browser)
            check_autostart(s)
        with s.program():
            check_switch(s, owner)
            check_leaving(s, owner)
            check_other_server(s, work / "other")
        browser.close()


if __name__ == "__main__":
    main()
