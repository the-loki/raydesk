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
        wait_for(drv.is_signed_out, 15)
        drv.login_keyboard()
        time.sleep(1)
        assert not drv.is_signed_in(), "Signed in without the key of the server"
        drv.save_native_screenshot("server-key")
        drv.xdo("type", KEY)
        drv.xdo("key", "Return")
        wait_for(drv.is_signed_in, 15)
    settings = Path(home) / ".config" / "raydesk" / "settings.json"
    assert settings.stat().st_mode & 0o077 == 0
    print("The server key was asked for once and saved privately.")


with tempfile.TemporaryDirectory() as folder:
    work = Path(folder)
    addr = free_port()
    with server(work, {"RAYDESK_SERVER_KEY": KEY}, addr) as url:
        owner = AccountClient.register(url, "alice", key=KEY)
        member = AccountClient.register(url, "bobby", key=KEY)
        check_server_settings(url, folder)

    # The address now comes from the settings as well.
    with server(work, {"RAYDESK_SERVER_KEY": KEY}, addr), process(
        BIN / "raydesk", env={"HOME": folder}
    ) as app:
        drv = GpuiDriver()
        drv.wait_main_window(app, timeout=18)
        wait_for(drv.is_signed_out, 15)
        drv.login_keyboard()
        wait_for(drv.is_signed_in, 15)
        drv.wait_modal_closed()
        drv.save_native_screenshot("home")

        drv.xdo("key", "ctrl+k")
        time.sleep(0.35)
        drv.save_native_screenshot("command-palette")
        drv.xdo("key", "Escape")
        drv.wait_modal_closed()

        drv.click_add_device(pause=0.35)
        drv.wait_modal_open()
        drv.save_native_screenshot("pairing-code")
        code = drv.copy_dialog_code()
        drv.wait_modal_closed()
        owner.pair_device(code, name="Laptop")
        time.sleep(3.3)
        drv.save_native_screenshot("managed")

        drv.click_device_action("rename", row=0, pause=0.1)
        drv.wait_modal_open()
        drv.xdo("key", "ctrl+a")
        drv.xdo("type", "Library")
        drv.xdo("key", "Return")
        wait_for(lambda: owner.orgs()[0]["devices"][0]["name"] == "Library", 3)
        drv.wait_modal_closed()

        drv.click_device_action("forget", row=0, pause=0.1)
        drv.wait_modal_open()
        drv.save_native_screenshot("forget")
        drv.confirm_modal(pause=0.1)
        wait_for(lambda: not owner.orgs()[0]["devices"], 3)
        drv.wait_modal_closed()
        print("Native pairing code, rename and removal passed.")

        drv.switch_rail_tab("org")
        drv.save_native_screenshot("organization")
        drv.click_org_header_action("create", pause=0.1)
        drv.wait_modal_open()
        drv.xdo("type", "Graphics")
        drv.xdo("key", "Return")
        wait_for(lambda: len(owner.orgs()) == 2, 3)
        drv.wait_modal_closed()
        drv.save_native_screenshot("created")

        drv.click_org_invite(pause=0.2)
        drv.wait_modal_open()
        invite = drv.copy_dialog_code()
        drv.wait_modal_closed()
        member.join_org(invite)
        time.sleep(3.4)
        drv.save_native_screenshot("members")

        drv.click_member_remove(row=1, pause=0.1)
        drv.wait_modal_open()
        drv.confirm_modal(pause=0.1)
        wait_for(lambda: len(owner.orgs()[1]["members"]) == 1, 4)
        drv.wait_modal_closed()
        print("Native organization, invitation and revocation passed.")

        code = member.issue_invite(org_id=2)
        drv.click_org_header_action("join", pause=0.1)
        drv.wait_modal_open()
        drv.xdo("type", "--delay", "3", "--", code)
        drv.xdo("key", "Return")
        wait_for(lambda: len(owner.orgs()) == 3, 5)
        drv.wait_modal_closed()
        assert next(o for o in owner.orgs() if o["id"] == 2)["role"] == "member"
        print("Native join passed.")

        drv.switch_rail_tab("password", pause=0.1)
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
        wait_for(drv.is_signed_out, 3)

        drv.xdo("type", new_pass)
        drv.xdo("key", "Return")
        wait_for(lambda: not drv.is_signed_out(), 4)
        owner = AccountClient.login(url, "alice", new_pass, key=KEY)
        assert len(owner.orgs()) == 3
        owner.change_password(new_pass, "replaced passphrase")
        wait_for(drv.is_signed_out, 6)
        print("Native password change, re-login and logout from another controller passed.")
