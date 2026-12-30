"""Exercise the packaged deployment from an isolated Linux desktop."""
from pathlib import Path
import base64
import hashlib
import os
import socket
import ssl
import subprocess as sp
import sys
import tempfile
from urllib.request import urlopen

from playwright.sync_api import expect, sync_playwright

from browser_page import pixel
from harness import ART, host, process, verify_assets, wait_for
from organizations import button, code

url = "https://desk.internal"
ca = os.environ["SSL_CERT_FILE"] = "/tmp/root.crt"
context = ssl.create_default_context(cafile=ca)


def ready():
    try:
        with urlopen(url + "/api/session", context=context, timeout=1) as response:
            return response.status == 204
    except OSError:
        return False


def key_pin():
    # Pin only the server key after checking the private CA and host name.
    with socket.create_connection(("desk.internal", 443), timeout=3) as conn:
        with context.wrap_socket(conn, server_hostname="desk.internal") as tls:
            cert = tls.getpeercert(binary_form=True)
    key = sp.check_output(["openssl", "x509", "-noout", "-pubkey", "-inform", "DER"], input=cert)
    der = sp.check_output(["openssl", "pkey", "-pubin", "-outform", "der"], input=key)
    return base64.b64encode(hashlib.sha256(der).digest()).decode()


def exercise(page):
    page.goto(url)
    signup = sys.argv[1] == "register"
    if signup:
        button(page, "注册账号").click()
    page.get_by_label("用户名", exact=True).fill("alice")
    page.get_by_label("密码", exact=True).fill("test-passphrase-long")
    if signup:
        button(page, "创建账号").click()
        expect(page.get_by_text("请向服务管理员索取注册码")).to_be_visible()
        page.get_by_label("注册码", exact=True).fill(os.environ["RAYDESK_SIGNUP_KEY"])
        button(page, "创建账号").click()
    else:
        button(page, "登录").click()
    expect(page.get_by_role("heading", name="我的设备")).to_be_visible()
    cookie = next(c for c in page.context.cookies() if c["name"] == "raydesk")
    assert cookie["secure"] and cookie["httpOnly"] and cookie["sameSite"] == "Strict"
    if not signup:
        expect(page.get_by_role("heading", name="Studio Linux")).to_be_visible()
        verify_assets(url, context)
        print("Account, device and current web assets verified after server restart.")
        return
    page.locator("#pair").click()
    pair = code(page, "配对码")
    with tempfile.TemporaryDirectory() as tmp, process(sys.executable, "tests/surface.py"), host(Path(tmp), url, pair):
        button(page, "连接").click(timeout=12500)
        pixel(page, 2)
        expect(page.locator("#route")).to_contain_text("中继", timeout=5000)
        page.locator("video").click()
        pixel(page, 1)
        page.screenshot(path=ART / "deploy.png")
        print("HTTPS, registration key, secure cookie, WSS and authenticated TURN passed.")
        Path("/tmp/connected").touch()
        expect(page.locator("#session")).not_to_be_visible(timeout=15000)
        wait_for(ready, 15)
        page.reload()
        button(page, "连接").click(timeout=15000)
        pixel(page, 1)
        page.keyboard.press("x")
        pixel(page, 0)
        print("The host reconnected after a server restart and accepted a new session.")


wait_for(ready, 15)
with sync_playwright() as pw:
    browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True,
                                args=["--ignore-certificate-errors-spki-list=" + key_pin()])
    try:
        exercise(browser.new_page())
    finally:
        browser.close()
