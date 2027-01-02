"""Drive organization and remembered-machine management in the native UI."""
from pathlib import Path
import json
import os
import signal
import socket
import subprocess as sp
import tempfile
import time

from PIL import Image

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
from usage import named


KEY = "studio-server-key"
LOST = 123456789


def settings_file(home):
    return Path(home) / ".config/raydesk/settings.json"


def saved_account(home):
    return json.loads(settings_file(home).read_text()).get("account")


def lost_picture(home):
    return settings_file(home).with_name("pictures") / f"{LOST}.png"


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
    settings = settings_file(home)
    assert settings.stat().st_mode & 0o077 == 0
    assert saved_account(home) == {"name": "alice", "password": DEFAULT_PASSWORD}
    # As if the login had expired while the program was not running.
    content = json.loads(settings.read_text())
    content["login"] = "raydesk=expired"
    # A computer that the account could reach then, and cannot see any more.
    content["recent"] = [
        {"id": LOST, "name": "Studio", "password": "12345678", "of_account": True}
    ]
    settings.write_text(json.dumps(content))
    lost_picture(home).parent.mkdir()
    Image.new("RGB", (48, 30), "green").save(lost_picture(home))
    print("The server key was asked for once, before anyone signed in, and saved privately.")


def check_shown_address(addr, home):
    """The server page shows the server that an answer is about, never one that was only typed."""
    drv = GpuiDriver()

    def wait_shown(wanted, *keys, timeout=5):
        pattern = f"^{wanted}$"
        drv.copy_code(lambda: drv.xdo("key", *keys, "ctrl+a", "ctrl+c"), pattern, timeout)

    def type_address(address):
        drv.open_page("server")
        drv.xdo("key", "ctrl+a")
        drv.xdo("type", address)

    with socket.create_server(("127.0.0.1", 0)) as silent, process(
        BIN / "raydesk", env={"HOME": home}
    ) as app:
        drv.wait_main_window(app, timeout=18)
        time.sleep(1)
        other = f"http://127.0.0.1:{silent.getsockname()[1]}"
        type_address(other)
        drv.open_page("home")
        with tempfile.TemporaryDirectory() as folder:
            with server(folder, {"RAYDESK_SERVER_KEY": "another-key"}, addr) as url:
                # The program asks for the key by itself, which is where the next key press goes.
                wait_for(lambda: not drv.is_ready(), 15)
                wait_shown(url, "shift+Tab")

        drv.open_page("home")
        type_address(other)
        drv.xdo("key", "Return")
        time.sleep(0.5)
        drv.open_page("home")
        drv.open_page("server")
        silent.close()
        wait_shown(other)
    assert json.loads(settings_file(home).read_text())["server"] == url
    print("The server page showed the server that had answered, or the one that had not.")


def check_late_invitation(drv, url):
    """An invitation opens nothing once someone has left the page that it was pasted into."""
    sp.run(
        ["xclip", "-selection", "clipboard", "-in"],
        input=f"{url}/#{LOST}.12345678".encode(),
        stdout=sp.DEVNULL,
        check=True,
    )
    drv.open_page("server")
    drv.xdo("key", "ctrl+a", "ctrl+v")
    (service,) = named("raydesk-server")
    os.kill(service, signal.SIGSTOP)
    try:
        drv.xdo("key", "Return")
        time.sleep(0.4)
        drv.xdo("key", "Escape")
        wait_for(drv.is_ready, 5)
    finally:
        os.kill(service, signal.SIGCONT)
    time.sleep(1.5)
    drv.save_native_screenshot("late-invitation")
    assert drv.modal_scrim_is_clear(), "The invitation interrupted whoever had left its page"
    print("An invitation waited for no one who had left the page.")


with tempfile.TemporaryDirectory() as folder:
    work = Path(folder)
    addr = free_port()
    with server(work, {"RAYDESK_SERVER_KEY": KEY}, addr) as url:
        owner = AccountClient.register(url, "alice", key=KEY)
        member = AccountClient.register(url, "bobby", key=KEY)
        check_server_settings(url, folder)
    check_shown_address(addr, folder)

    # The address comes from the settings, and the saved password replaces the expired login.
    with server(work, {"RAYDESK_SERVER_KEY": KEY}, addr), process(
        BIN / "raydesk", env={"HOME": folder}
    ) as app:
        drv = GpuiDriver()
        drv.wait_main_window(app, timeout=18)
        wait_for(drv.is_signed_in, 15)
        drv.wait_modal_closed()
        drv.save_native_screenshot("home")
        wait_for(lambda: not lost_picture(folder).exists(), 5)
        assert json.loads(settings_file(folder).read_text())["recent"] == []

        # An account without computers is offered to add this one, and a code for another.
        drv.add_by_code()
        drv.save_native_screenshot("pairing-code")
        code = drv.copy_dialog_code()
        drv.wait_modal_closed()
        owner.pair_device(code, name="Laptop")
        time.sleep(3.3)
        drv.save_native_screenshot("managed")
        check_late_invitation(drv, url)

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

        drv.open_page("account")
        drv.save_native_screenshot("account")
        drv.click_account("create", pause=0.1)
        drv.wait_modal_open()
        drv.xdo("type", "Graphics")
        drv.xdo("key", "Return")
        wait_for(lambda: len(owner.orgs()) == 2, 3)
        drv.wait_modal_closed()
        drv.save_native_screenshot("created")

        drv.click_account("invite", pause=0.2)
        drv.wait_modal_open()
        invite = drv.copy_dialog_code()
        drv.wait_modal_closed()
        member.join_org(invite)
        time.sleep(3.4)
        drv.save_native_screenshot("members")

        drv.click_account("remove", row=1, pause=0.1)
        drv.wait_modal_open()
        drv.confirm_removal(pause=0.1)
        wait_for(lambda: len(owner.orgs()[1]["members"]) == 1, 4)
        drv.wait_modal_closed()
        print("Native organization, invitation and revocation passed.")

        code = member.issue_invite(org_id=2)
        drv.click_account("join", pause=0.1)
        drv.wait_modal_open()
        drv.xdo("type", "--delay", "3", "--", code)
        drv.xdo("key", "Return")
        wait_for(lambda: len(owner.orgs()) == 3, 5)
        drv.wait_modal_closed()
        assert next(o for o in owner.orgs() if o["id"] == 2)["role"] == "member"
        print("Native join passed.")

        drv.click_account("password", pause=0.1)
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
        # The program goes on with the new password by itself.
        wait_for(lambda: saved_account(folder)["password"] == new_pass, 4)
        wait_for(drv.is_signed_in, 6)
        owner = AccountClient.login(url, "alice", new_pass, key=KEY)
        assert len(owner.orgs()) == 3

        # Signing out keeps the password for the next time.
        drv.open_page("account")
        drv.click_account("logout")
        wait_for(lambda: not drv.is_signed_in(), 6)
        drv.open_page("account")
        drv.save_native_screenshot("saved-password")
        drv.xdo("key", "Return")
        wait_for(drv.is_signed_in, 6)

        # A password that was changed elsewhere is not good any more.
        owner.change_password(new_pass, "replaced passphrase")
        wait_for(lambda: saved_account(folder) is None, 8)
        assert not drv.is_signed_in()
        drv.save_native_screenshot("signed-out")
        drv.click_form("keep-password")
        drv.click_form("user")
        drv.login_keyboard("alice", "replaced passphrase")
        wait_for(drv.is_signed_in, 6)
        assert saved_account(folder) is None
        print("Native password change, saved password and logout from another controller passed.")
