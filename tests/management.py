"""Drive organization and remembered-machine management in the native UI."""
from pathlib import Path
import tempfile
import time

from gpui_driver import GpuiDriver
from harness import (
    AccountClient,
    BIN,
    DEFAULT_PASSWORD,
    free_port,
    process,
    server,
    wait_for,
)


KEY = "studio-server-key"


def check_server_settings(url, home):
    """The program asks for a missing server key, then remembers the server and its key."""
    drv = GpuiDriver()
    with process(BIN / "raydesk", env={"RAYDESK_SERVER": url, "HOME": home}) as app:
        drv.wait_main_window(app, timeout=18)
        time.sleep(2)
        assert not (Path(home) / ".config/raydesk/machine.json").exists()
        drv.save_native_screenshot("server-key")
        drv.xdo("type", KEY)
        drv.xdo("key", "Return")
        wait_for((Path(home) / ".config/raydesk/machine.json").exists, 15)
        drv.sign_in()
    settings = Path(home) / ".config" / "raydesk" / "settings.json"
    assert settings.stat().st_mode & 0o077 == 0
    print("The server key was asked for once, before anyone signed in, and saved privately.")


with tempfile.TemporaryDirectory() as folder:
    work = Path(folder)
    addr = free_port()
    with server(work, {"RAYDESK_SERVER_KEY": KEY}, addr) as url:
        owner = AccountClient.register(url, "alice", key=KEY)
        member = AccountClient.register(url, "bobby", key=KEY)
        check_server_settings(url, folder)

    # The address and the login now come from the settings.
    with server(work, {"RAYDESK_SERVER_KEY": KEY}, addr), process(
        BIN / "raydesk", env={"HOME": folder}
    ) as app:
        drv = GpuiDriver()
        drv.wait_main_window(app, timeout=18)
        wait_for(drv.is_signed_in, 15)
        drv.switch_rail_tab("home")
        drv.wait_modal_closed()
        drv.save_native_screenshot("home")

        # An account without computers is offered to add this one, and a code for another.
        drv.add_by_code()
        drv.save_native_screenshot("pairing-code")
        code = drv.copy_dialog_code()
        drv.wait_modal_closed()
        owner.pair_device(code, name="Laptop")
        time.sleep(3.3)
        drv.save_native_screenshot("managed")

        drv.click_computer("more")
        drv.save_native_screenshot("computer-menu")
        drv.click_computer("rename", pause=0.1)
        drv.wait_modal_open()
        drv.xdo("key", "ctrl+a")
        drv.xdo("type", "Library")
        drv.xdo("key", "Return")
        wait_for(lambda: owner.orgs()[0]["devices"][0]["name"] == "Library", 3)
        drv.wait_modal_closed()

        drv.choose_for_computer("remove", pause=0.1)
        drv.wait_modal_open()
        drv.save_native_screenshot("forget")
        drv.confirm_removal(pause=0.1)
        wait_for(lambda: not owner.orgs()[0]["devices"], 3)
        drv.wait_modal_closed()
        print("Native pairing code, rename and removal passed.")

        drv.switch_rail_tab("org")
        drv.save_native_screenshot("organization")
        drv.click_org("create", pause=0.1)
        drv.wait_modal_open()
        drv.xdo("type", "Graphics")
        drv.xdo("key", "Return")
        wait_for(lambda: len(owner.orgs()) == 2, 3)
        drv.wait_modal_closed()
        drv.save_native_screenshot("created")

        drv.click_org("invite", pause=0.2)
        drv.wait_modal_open()
        invite = drv.copy_dialog_code()
        drv.wait_modal_closed()
        member.join_org(invite)
        time.sleep(3.4)
        drv.save_native_screenshot("members")

        drv.click_org("remove", row=1, tabs=True, pause=0.1)
        drv.wait_modal_open()
        drv.confirm_removal(pause=0.1)
        wait_for(lambda: len(owner.orgs()[1]["members"]) == 1, 4)
        drv.wait_modal_closed()
        print("Native organization, invitation and revocation passed.")

        code = member.issue_invite(org_id=2)
        drv.click_org("join", tabs=True, pause=0.1)
        drv.wait_modal_open()
        drv.xdo("type", "--delay", "3", "--", code)
        drv.xdo("key", "Return")
        wait_for(lambda: len(owner.orgs()) == 3, 5)
        drv.wait_modal_closed()
        assert next(o for o in owner.orgs() if o["id"] == 2)["role"] == "member"
        print("Native join passed.")

        drv.switch_rail_tab("account")
        drv.save_native_screenshot("account-menu")
        drv.xdo("key", "Escape")
        drv.choose_for_account("password", pause=0.1)
        drv.wait_modal_open()
        drv.save_native_screenshot("change-password")
        new_pass = " new passphrase for alice "
        drv.xdo("type", DEFAULT_PASSWORD)
        drv.xdo("key", "Tab")
        drv.xdo("type", new_pass)
        drv.xdo("key", "Tab")
        drv.xdo("type", new_pass)
        drv.xdo("key", "Return")
        wait_for(lambda: owner.me_status() == 401, 4)
        wait_for(lambda: not drv.is_signed_in(), 3)
        drv.save_native_screenshot("signed-out")

        drv.xdo("type", new_pass)
        drv.xdo("key", "Return")
        wait_for(drv.is_signed_in, 6)
        owner = AccountClient.login(url, "alice", new_pass, key=KEY)
        assert len(owner.orgs()) == 3
        owner.change_password(new_pass, "replaced passphrase")
        wait_for(lambda: not drv.is_signed_in(), 6)
        print("Native password change, re-login and logout from another controller passed.")
