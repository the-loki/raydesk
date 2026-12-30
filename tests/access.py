"""Check who may enter a machine that is shared from a terminal, and stopping it with Ctrl+C."""
from pathlib import Path
import json
import os
import signal
import subprocess
import sys
import tempfile

from playwright.sync_api import expect, sync_playwright

from browser_page import connect, enroll, open_session_menu, pixel, sign_in
from harness import AccountClient, connection_code, pair_host, process, server, wait_for


def disconnect(page):
    open_session_menu(page)
    page.get_by_role("button", name="断开", exact=True).click()
    expect(page.locator("#session")).to_be_hidden()


def refused(page, secret):
    connect(page, secret)
    expect(page.get_by_text("连接密码或连接码不正确")).to_be_visible(timeout=8000)
    expect(page.locator("#session")).to_be_hidden()
    assert page.locator("video").evaluate("v => !v.srcObject")
    expect(page.get_by_text("连接密码或连接码不正确")).to_be_hidden(timeout=12000)


with tempfile.TemporaryDirectory() as tmp, sync_playwright() as pw:
    work = Path(tmp)
    browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
    log = work / "host.log"
    with server(work) as url, process(sys.executable, "tests/surface.py"):
        owner = browser.new_page()
        app = pair_host(work, url, enroll(owner, url))
        member = AccountClient.register(url, "bobby")
        member.join_org(AccountClient.login(url).issue_invite())
        guest = sign_in(browser, url, "bobby")
        with log.open("w") as out, process(*app, "run", stderr=out) as endpoint:
            code = connection_code(log)
            connect(owner)
            pixel(owner, 2)
            disconnect(owner)
            print("The account that enrolled the machine entered without a secret.")

            refused(guest, "00000000")
            connect(guest, f" {code[:4]} {code[4:]} ")
            pixel(guest, 2)
            guest.locator("video").click()
            pixel(guest, 1)
            disconnect(guest)
            wait_for(lambda: connection_code(log) != code)
            refused(guest, code)
            print("Another account entered once with the code, which then changed.")

            connect(guest, connection_code(log))
            pixel(guest, 1)
            endpoint.send_signal(signal.SIGINT)
            assert endpoint.wait(timeout=2) == 0
            expect(guest.locator("#session")).to_be_hidden()
    browser.close()
    with log.open("w") as out, process(*app, "run", stderr=out) as endpoint:
        wait_for(lambda: "连接结束" in log.read_text())
        endpoint.send_signal(signal.SIGINT)
        assert endpoint.wait(timeout=1) == 0
        print("Ctrl+C stopped the program during a session and while it waited to retry.")

    home = work / "home"
    settings = home / ".config" / "raydesk" / "settings.json"
    settings.parent.mkdir(parents=True)
    settings.write_text(json.dumps({"password": "hash", "fps": 120}))
    env = {**os.environ, "HOME": str(home), "XDG_CONFIG_HOME": str(home / ".config")}
    subprocess.run([*app, "unpair", "--local"], env=env, check=True)
    left = json.loads(settings.read_text())
    assert "password" not in left and left["fps"] == 120
    print("Unpairing in a terminal forgot the connection password.")
