"""Check who may enter a machine that is shared from a terminal, and stopping it with Ctrl+C."""
from pathlib import Path
import json
import os
import re
import signal
import subprocess as sp
import sys
import tempfile
import time

from playwright.sync_api import expect, sync_playwright

from browser_page import connect, dial, enroll, open_session_menu, pixel, sign_in
from harness import ART, AccountClient, BIN, pair_host, process, random_password, server, wait_for

WRONG = "密码不对"
PASSWORD = "correct horse battery"
DAY = 24 * 60 * 60


def disconnect(page):
    open_session_menu(page)
    page.get_by_role("button", name="断开", exact=True).click()
    expect(page.locator("#session")).to_be_hidden()


def refused(page, call):
    call("00000000")
    expect(page.get_by_text(WRONG)).to_be_visible(timeout=8000)
    expect(page.locator("#session")).to_be_hidden()
    assert page.locator("video").evaluate("v => !v.srcObject")


def check_accounts(browser, work, url):
    """The account that enrolled a machine enters directly, others with its password."""
    log = work / "host.log"
    owner = browser.new_page()
    app = pair_host(work, url, enroll(owner, url))
    AccountClient.register(url, "bobby").join_org(AccountClient.login(url).issue_invite())
    guest = sign_in(browser, url, "bobby")
    with log.open("w") as out, process(*app, "run", stderr=out) as endpoint:
        password = random_password(log)
        connect(owner)
        pixel(owner, 2)
        disconnect(owner)
        print("The account that enrolled the machine entered without a password.")

        refused(guest, lambda wrong: connect(guest, wrong))
        connect(guest, f" {password[:4]} {password[4:]} ")
        pixel(guest, 2)
        guest.locator("video").click()
        pixel(guest, 1)
        disconnect(guest)
        connect(guest, password)
        pixel(guest, 1)
        assert random_password(log) == password
        print("Another account entered repeatedly with the random password.")

        endpoint.send_signal(signal.SIGINT)
        assert endpoint.wait(timeout=2) == 0
        expect(guest.locator("#session")).to_be_hidden()
    return app, log


def check_without_accounts(browser, work, url):
    """A machine gets a number by itself, which anyone calls with its passwords."""
    log = work / "free.log"
    env = {"HOME": str(work / "free")}
    machine = work / "free.json"
    run = [BIN / "raydesk", "--config", machine, "run"]
    page = browser.new_page()
    page.goto(url)
    page.screenshot(path=ART / "entry.png")
    with log.open("w") as out, process(*run, "--server", url, "--single-use", stderr=out, env=env):
        once = random_password(log)
        number = re.search(r"设备号 (\d{9})", log.read_text())[1]
        assert machine.stat().st_mode & 0o077 == 0
        refused(page, lambda wrong: dial(page, number, wrong))
        dial(page, f"{number[:3]} {number[3:6]}-{number[6:]}", once)
        pixel(page, 1)
        page.locator("video").click()
        pixel(page, 1)
        disconnect(page)
        wait_for(lambda: random_password(log) != once)
        refused(page, lambda _: dial(page, number, once))
        print("Nobody had an account, and each password worked once.")

    with log.open("w") as out, process(*run, stderr=out, env=env):
        random = random_password(log)
        assert re.search(r"设备号 (\d{9})", log.read_text())[1] == number
    choose = lambda password: sp.run(
        [BIN / "raydesk", "password"],
        input=password + "\n",
        text=True,
        check=True,
        env={**os.environ, **env},
    )
    choose(PASSWORD)
    with log.open("w") as out, process(*run, stderr=out, env=env):
        assert random_password(log) == random
        for password in (PASSWORD, random, PASSWORD):
            dial(page, number, password)
            pixel(page, 1)
            disconnect(page)
        assert PASSWORD not in log.read_text()
        print("The permanent password worked beside the random one, any number of times.")
        member = sign_in(browser, url, "bobby")
        dial(member, number, random)
        pixel(member, 1)
        disconnect(member)
        expect(member.get_by_role("heading", name="电脑", exact=True)).to_be_visible()
        print("The number and the password outlasted a restart, and an account used them too.")
    choose("")
    settings = work / "free" / ".config" / "raydesk" / "settings.json"
    kept = json.loads(settings.read_text())
    kept["random"]["since"]["secs_since_epoch"] = int(time.time()) - DAY + 15
    settings.write_text(json.dumps(kept))
    with log.open("w") as out, process(*run, stderr=out, env=env):
        assert random_password(log) == random
        refused(page, lambda _: dial(page, number, PASSWORD))
        print("Nobody entered with the permanent password after it was turned off.")
        wait_for(lambda: random_password(log) != random, 75)
        refused(page, lambda _: dial(page, number, random))
        dial(page, number, random_password(log))
        pixel(page, 1)
        disconnect(page)
        assert json.loads(settings.read_text())["random"]["digits"] == random_password(log)
        print("The random password changed by itself after a day.")
    dial(page, "123 456 789", "00000000")
    expect(page.get_by_text("无法连接")).to_be_visible(timeout=8000)
    expect(page.locator("#dial")).to_be_visible()


with tempfile.TemporaryDirectory() as tmp, sync_playwright() as pw:
    work = Path(tmp)
    # Programs that this test starts must not find the settings of whoever runs it.
    os.environ["HOME"] = str(work / "home")
    browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
    with server(work) as url, process(sys.executable, "tests/surface.py"):
        app, log = check_accounts(browser, work, url)
        check_without_accounts(browser, work, url)
    browser.close()
    with log.open("w") as out, process(*app, "run", stderr=out) as endpoint:
        wait_for(lambda: "连接结束" in log.read_text())
        endpoint.send_signal(signal.SIGINT)
        assert endpoint.wait(timeout=1) == 0
        print("Ctrl+C stopped the program during a session and while it waited to retry.")
