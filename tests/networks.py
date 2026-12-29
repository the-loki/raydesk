"""Real ICE fallback between two internal networks with no shared endpoint subnet."""
import asyncio
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess as sp
import sys
import tempfile
from urllib.request import urlopen

from playwright.sync_api import expect, sync_playwright

from browser import pixel
from gpui_driver import launch_gpui
from harness import ART, BIN, DEFAULT_PASSWORD, host, process, register_host_code, wait_for

url = "http://127.0.0.1:9120"
transport = os.environ["TURN_TRANSPORT"]


async def forward(source, dest):
    async def handle(reader, writer):
        remote, back = await asyncio.open_connection(*dest)

        async def copy(src, dst):
            try:
                while part := await src.read(65536):
                    dst.write(part)
                    await dst.drain()
            except ConnectionError:
                pass
            finally:
                dst.close()
        await asyncio.gather(copy(reader, back), copy(remote, writer))
    async with await asyncio.start_server(handle, *source) as bound:
        await bound.serve_forever()


def broker():
    key = secrets.token_hex(32)
    addresses = socket.gethostbyname_ex(socket.gethostname())[2]
    print("TURN binds", addresses, transport)
    assert len(addresses) == 2
    turn = ["turnserver", "-n", "--no-cli", "--no-tls", "--no-dtls", "--no-multicast-peers",
            "--use-auth-secret", "--realm=raydesk.test", "--static-auth-secret=" + key,
            "--userdb=/tmp/turn.db", "--pidfile=/tmp/turn.pid", "--log-file=stdout", "--relay-threads=2",
            "--min-port=49200", "--max-port=49250"]
    if transport == "tcp":
        turn.append("--no-udp")
    for addr in addresses:
        turn.extend(["-L", addr, "-E", addr])
    settings = {"RAYDESK_ICE": f"turn:broker:3478?transport={transport}",
                "RAYDESK_TURN_SECRET":key, "RAYDESK_DB":"/tmp/server.db"}
    with open(ART / f"networks-{transport}.log","w") as log, process(
        *turn, stdout=log, stderr=sp.STDOUT
    ) as relay, process(BIN / "raydesk-server",env=settings) as server:
        def ready():
            assert relay.poll() is None and server.poll() is None
            with socket.socket() as probe:
                return probe.connect_ex(("127.0.0.1",9120)) == 0
        wait_for(ready)
        # Only HTTP and WebSocket signaling see this loopback test adapter.
        asyncio.run(forward(("0.0.0.0",19120),("127.0.0.1",9120)))


def viewer(work):
    with sync_playwright() as pw:
        browser=pw.chromium.launch(executable_path="/usr/bin/chromium",headless=True)
        try:
            page=browser.new_page()
            policies=[]
            def receive(packet):
                data=json.loads(packet)
                if data.get("type")=="start":
                    policies.append(data["relay"])
            page.on("websocket",lambda ws:ws.on("framereceived",receive))
            page.goto(url)
            page.get_by_label("用户名",exact=True).fill("alice")
            page.get_by_label("密码",exact=True).fill(DEFAULT_PASSWORD)
            page.get_by_role("button",name="登录",exact=True).click()
            page.get_by_role("button",name="连接",exact=True).first.click(timeout=14000)
            pixel(page,2)
            assert policies == [False], policies
            expect(page.locator("#route")).to_contain_text("中继", timeout=5000)
            page.locator("video").click()
            pixel(page,1)
            page.keyboard.press("x")
            pixel(page,0)
            print("Chromium automatic TURN fallback with", transport, "delivered video and input.")
            page.screenshot(path=ART / f"automatic-{transport}.png")
        finally:
            browser.close()
    os.environ.update(VK_ICD_FILENAMES="/dev/null", XDG_RUNTIME_DIR=str(work))
    with launch_gpui(work, url) as drv:
        try:
            wait_for(lambda: drv.canvas_has_channel(0), 20)
            drv.click_canvas()
            wait_for(lambda: drv.canvas_has_channel(1))
            drv.xdo("key", "x")
            wait_for(lambda: drv.canvas_has_channel(0))
            drv.save_native_screenshot(f"automatic-{transport}")
        except Exception:
            drv.save_native_screenshot(f"automatic-{transport}-failure")
            raise
        drv.disconnect_shortcut()
        wait_for(lambda: not drv.canvas_has_channel(0))
        print("GPUI automatic TURN fallback with", transport, "delivered video and input.")


def endpoint(role):
    routes = sp.check_output(["ip", "-4", "route"], text=True)
    print(role, routes.strip())
    assert "default" not in routes

    def ready():
        try:
            with urlopen(url + "/api/session", timeout=2) as r:
                return r.status == 204
        except OSError:
            return False

    with process(sys.executable, __file__, "adapter"), tempfile.TemporaryDirectory() as tmp:
        wait_for(ready,12)
        if role == "host":
            with process(sys.executable,"tests/surface.py"), host(Path(tmp),url,register_host_code(url)) as p:
                Path("/tmp/paired").touch()
                p.wait(timeout=80)
                raise RuntimeError("host ended early")
        viewer(Path(tmp))


mode = sys.argv[1]
if mode == "broker":
    broker()
elif mode == "adapter":
    asyncio.run(forward(("127.0.0.1",9120),("broker",19120)))
else:
    endpoint(mode)
