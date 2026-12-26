"""Real browser, server and isolated Linux desktop. Run inside the test image."""
from contextlib import contextmanager
from pathlib import Path
import os
import socket
import subprocess as sp
import tempfile
import time
import secrets
import sys

from playwright.sync_api import expect, sync_playwright

BIN = Path(os.getenv("BIN", "target/debug"))
ART = Path("target/qa")
ART.mkdir(parents=True, exist_ok=True)


@contextmanager
def process(*args, env=None, **kwargs):
    p = sp.Popen(args, env={**os.environ, **(env or {})}, **kwargs)
    try:
        yield p
    finally:
        if p.poll() is None:
            p.terminate()
            try:
                p.wait(5)
            except sp.TimeoutExpired:
                p.kill()
                p.wait()


def wait_for(condition, timeout=10):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if value := condition():
            return value
        time.sleep(0.05)
    raise TimeoutError(f"condition timed out in {timeout}s")


@contextmanager
def server(work, env=None):
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        addr = s.getsockname()
    with process(BIN / "raydesk-server", env={
        "RAYDESK_LISTEN": f"{addr[0]}:{addr[1]}", "RAYDESK_DB": str(work / "db"),
        **(env or {})
    }) as service:
        def ready():
            assert service.poll() is None
            with socket.socket() as probe:
                return probe.connect_ex(addr) == 0
        wait_for(ready)
        yield f"http://{addr[0]}:{addr[1]}"


@contextmanager
def network(work):
    if "--relay" not in sys.argv:
        yield {}
        return
    ip=socket.gethostbyname(socket.gethostname())
    secret=secrets.token_hex(32)
    with (ART/"turn.log").open("w") as log, process("turnserver","-n","--no-cli",
        "--no-tls","--no-dtls","--no-multicast-peers","--use-auth-secret","--realm=raydesk.test",
        "--static-auth-secret="+secret,"-L",ip,"-E",ip,"--pidfile="+str(work/"turn.pid"),
        "--log-file=stdout","--relay-threads=2","--min-port=49200","--max-port=49249",
        stdout=log,stderr=sp.STDOUT) as turn:
        def ready():
            assert turn.poll() is None
            with socket.socket() as check:
                return check.connect_ex((ip,3478)) == 0
        wait_for(ready)
        yield {"RAYDESK_ICE":f"turn:{ip}:3478?transport=udp","RAYDESK_TURN_SECRET":secret,"RAYDESK_RELAY_ONLY":"1"}


def enroll(page, url):
    page.goto(url, wait_until="networkidle")
    page.screenshot(path=ART / "login.png")
    page.get_by_role("button", name="注册账号").click(timeout=3000)
    page.get_by_label("用户名", exact=True).fill("alice")
    page.get_by_label("密码", exact=True).fill("test-passphrase-long")
    page.get_by_role("button", name="创建账号").click()
    expect(page.get_by_role("heading", name="我的设备")).to_be_visible()
    page.get_by_role("button", name="退出登录").click()
    page.get_by_label("用户名", exact=True).fill("alice")
    page.get_by_label("密码", exact=True).fill("test-passphrase-long")
    page.get_by_role("button", name="登录", exact=True).click()
    page.get_by_role("button", name="添加设备").first.click()
    expect(page.get_by_label("配对码",exact=True)).to_be_visible()
    code=page.get_by_label("配对码",exact=True).input_value()
    assert len(code)>=32
    page.keyboard.press("Escape")
    return code


@contextmanager
def host(work, url, code):
    config = work/"machine.json"
    app = [BIN / "raydesk-host","--config",config]
    sp.run([*app, "pair", "--server", url, "--name", "Studio Linux"], input=code+"\n", text=True, check=True)
    assert config.stat().st_mode & 0o077 == 0
    with process(*app, "run", "--unattended", "--inbox", work/"inbox") as host_process:
        yield host_process


def pixel(page, channel):
    page.wait_for_function("""channel=>{
        const v = document.querySelector("video")
        if (!v || !v.videoWidth) return false
        const ctx = document.createElement("canvas").getContext("2d")
        ctx.drawImage(v,0,0,1,1)
        const p = ctx.getImageData(0,0,1,1).data
        return p[channel] > 140 && p[(channel+1)%3] < 125 && p[(channel+2)%3] < 125
    }""", arg=channel, timeout=15000)


def operate(page):
    connect = page.get_by_role("button", name="连接", exact=True).first
    expect(connect).to_be_enabled(timeout=8000)
    page.screenshot(path=ART/"devices.png")
    connect.click()
    pixel(page,2)
    page.locator("video").click()
    pixel(page,1)
    page.keyboard.press("x")
    pixel(page,0)
    route="中继" if "--relay" in sys.argv else "直连"
    expect(page.locator("#route")).to_contain_text(route)
    print("Selected ICE path",page.locator("#route").inner_text())
    page.screenshot(path=ART/("relay.png" if "--relay" in sys.argv else "session.png"))
    print("Real video, click and key feedback passed.")
    from Xlib import display
    remote=display.Display()
    page.locator("video").focus()
    page.keyboard.down("a")
    wait_for(lambda:remote.query_keymap()[4]&64)
    page.evaluate("document.getElementById('end').click()")
    wait_for(lambda:not remote.query_keymap()[4]&64)
    remote.close()
    page.keyboard.up("a")
    expect(page.get_by_role("heading",name="我的设备")).to_be_visible()


def main():
    with tempfile.TemporaryDirectory() as temp, sync_playwright() as pw:
        work=Path(temp)
        with network(work) as settings, server(work, settings) as url:
            browser=pw.chromium.launch(executable_path="/usr/bin/chromium",headless=True)
            context=browser.new_context(viewport={"width":1380,"height":870},permissions=["clipboard-read","clipboard-write"])
            page=context.new_page()
            errors=[]
            page.on("pageerror",lambda err:errors.append(str(err)))
            page.on("console",lambda msg:print("browser",msg.text) if msg.type in ("warning","error") else None)
            page.set_default_timeout(5000)
            try:
                code=enroll(page,url)
                assert code and not errors,errors
                print("Browser registration, login and pairing passed.")
                with process(sys.executable, "tests/surface.py"), host(work,url,code) as service:
                    assert service.poll() is None
                    operate(page)
                    assert not errors,errors
            finally:
                page.screenshot(path=ART/"last.png")
                browser.close()


if __name__=="__main__":
    main()
