"""Real automatic relay fallback between two internal networks with no shared subnet."""
import asyncio
import json
import os
from pathlib import Path
import socket
import subprocess as sp
import sys
import tempfile
from urllib.request import urlopen

from playwright.sync_api import expect, sync_playwright

from browser_page import pixel
from gpui_driver import launch_gpui
from harness import ART, BIN, DEFAULT_PASSWORD, host, process, register_host_code, wait_for

url = "http://127.0.0.1:9120"
transport = os.environ["TURN_TRANSPORT"]


def set_nodelay(writer):
    sock = writer.get_extra_info("socket")
    if sock is not None:
        sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)


async def forward(source, dest, label=None):
    async def handle(reader, writer):
        if label:
            print(f"TCP {label} accepted on {source[0]}:{source[1]}", flush=True)
        remote, back = await asyncio.open_connection(*dest)
        set_nodelay(writer)
        set_nodelay(back)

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


class UdpBlackhole(asyncio.DatagramProtocol):
    def datagram_received(self, data, addr):
        pass


async def serve_tcp_only(addresses):
    loop = asyncio.get_running_loop()
    transports = []
    try:
        for addr in addresses:
            sock, _ = await loop.create_datagram_endpoint(UdpBlackhole, local_addr=(addr, 3478))
            transports.append(sock)
        await asyncio.gather(
            forward(("0.0.0.0", 19120), ("127.0.0.1", 9120)),
            *(forward((addr, 3478), ("127.0.0.1", 3478), label="relay") for addr in addresses),
        )
    finally:
        for sock in transports:
            sock.close()


def broker():
    assert transport in ("udp", "tcp"), transport
    addresses = socket.gethostbyname_ex(socket.gethostname())[2]
    print("Embedded relay binds", addresses, transport, flush=True)
    assert len(addresses) == 2
    relay_listen = "127.0.0.1:3478" if transport == "tcp" else "0.0.0.0:3478"
    settings = {
        "RAYDESK_RELAY_LISTEN": relay_listen,
        "RAYDESK_PUBLIC_IP": "broker",
        "RAYDESK_DB": "/tmp/server.db",
    }
    with open(ART / f"networks-{transport}.log", "w") as log, process(
        BIN / "raydesk-server", env=settings, stdout=log, stderr=sp.STDOUT
    ) as server:
        def ready():
            assert server.poll() is None
            for port in (9120, 3478):
                with socket.socket() as probe:
                    if probe.connect_ex(("127.0.0.1", port)) != 0:
                        return False
            return True
        wait_for(ready)
        # Only HTTP and WebSocket signaling see this loopback adapter (plus TCP-only :3478 when testing TCP fallback).
        if transport == "tcp":
            asyncio.run(serve_tcp_only(addresses))
        else:
            asyncio.run(forward(("0.0.0.0", 19120), ("127.0.0.1", 9120)))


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
        print("GPUI automatic native-v1 relay fallback with", transport, "delivered video and input.")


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
