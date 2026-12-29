"""Start a GPUI host from a private home and connect from a headless browser."""
from pathlib import Path
import json
import os
import tempfile
import time
from browser import BIN, ART, expect, process, server, sync_playwright, wait_for
from native import register, screenshot, xdo


with tempfile.TemporaryDirectory() as temp, sync_playwright() as pw:
    work = Path(temp)
    machine = work / ".config" / "raydesk" / "machine.json"
    with server(work) as url:
        code = register(url)
        browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
        page = browser.new_page()
        page.goto(url)
        page.get_by_label("用户名", exact=True).fill("alice")
        page.get_by_label("密码", exact=True).fill("test-passphrase-long")
        page.get_by_role("button", name="登录", exact=True).click()
        connect = page.get_by_role("button", name="连接", exact=True).first
        disconnect = page.get_by_role("button", name="断开", exact=True)
        env = {"HOME": str(work), "RAYDESK_SERVER": url}

        def window(p):
            def visible():
                assert p.poll() is None
                try:
                    return xdo("search", "--onlyvisible", "--name", "^Raydesk$").splitlines()[0]
                except Exception:
                    return None
            global wid
            wid = wait_for(visible, 20)
            xdo("windowfocus", "--sync", wid)
            time.sleep(1.2)
            click(962, 28)

        def aux_window(title, expected_size=None):
            from Xlib import X
            from Xlib.display import Display
            d = Display()
            try:
                atom = d.intern_atom("_NET_WM_NAME")
                utf8 = d.intern_atom("UTF8_STRING")
                for w in d.screen().root.query_tree().children:
                    try:
                        if w.get_attributes().map_state != X.IsViewable:
                            continue
                        prop = w.get_full_property(atom, utf8)
                        name = prop.value.decode("utf-8", "ignore") if prop else ""
                        if name == title:
                            g = w.get_geometry()
                            if expected_size and (g.width, g.height) != expected_size:
                                continue
                            return str(w.id)
                    except Exception:
                        continue
                return None
            finally:
                d.close()

        def click(x, y):
            xdo("mousemove", "--window", wid, x, y, "click", 1)
            time.sleep(.35)

        host_log = work / "host.log"
        with host_log.open("w") as log, process(BIN / "raydesk", env=env, stderr=log) as p:
            window(p)
            screenshot("pair")
            xdo("type", "Study")
            xdo("key", "Tab")
            xdo("type", "--delay", "3", "--", code)
            xdo("key", "Return")
            time.sleep(.7)
            screenshot("paired")
            wait_for(machine.exists, 3)
            assert json.loads(machine.read_text())["enrollment"]["id"] == 1
            assert machine.stat().st_mode & 0o077 == 0
            print("GPUI enrolled the local desktop.")
            click(660, 304)
            screenshot("high-rate")
            xdo("key", "Return")
            wait_for(lambda: aux_window("Raydesk 共享", (388, 58)), 5)
            expect(connect).to_be_enabled(timeout=10000)
            connect.click()
            consent_wid = wait_for(lambda: aux_window("Raydesk 授权", (408, 264)), 5)
            time.sleep(.4)
            screenshot("request")
            assert page.locator("video").evaluate("v=>v.videoWidth") == 0
            xdo("windowfocus", "--sync", consent_wid)
            xdo("key", "Escape")
            wait_for(lambda: not aux_window("Raydesk 授权"), 4)
            expect(page.locator("#session")).to_be_hidden(timeout=4000)
            print("Declining consent in GPUI closed the browser session.")
            time.sleep(.7)
            connect.click()
            consent_wid = wait_for(lambda: aux_window("Raydesk 授权"), 5)
            time.sleep(.4)
            xdo("mousemove", "--window", consent_wid, 299, 225, "click", 1)
            wait_for(lambda: not aux_window("Raydesk 授权"), 4)
            page.wait_for_function("() => document.querySelector('video').videoWidth === 1152", timeout=8000)
            assert "1152x800 120fps" in host_log.read_text(), "High frame rate was not applied"
            screenshot("sharing")
            page.screenshot(path=ART / "browser-controls-gpui.png")
            xdo("windowfocus", "--sync", wid)
            xdo("key", "Escape")
            wait_for(lambda: not aux_window("Raydesk 共享"), 4)
            expect(page.locator("#session")).to_be_hidden(timeout=5000)
            print("Approval shared a real desktop. Stop ended the session.")
        with host_log.open("w") as log, process(BIN / "raydesk", env=env, stderr=log) as p:
            window(p)
            screenshot("remembered")
            click(520, 364)
            xdo("key", "Return")
            connect.click(timeout=12000)
            page.wait_for_function("() => document.querySelector('video').videoWidth === 1152", timeout=8000)
            assert "1152x800 60fps" in host_log.read_text(), "The default frame rate should be 60"
            disconnect.click()
            time.sleep(.8)
            xdo("windowfocus", "--sync", wid)
            xdo("key", "Escape")
            print("Saved pairing and explicit unattended mode passed.")
            time.sleep(.3)
            click(520, 481)
            screenshot("unpair")
            click(520, 340)
            wait_for(lambda: not machine.exists(), 4)
            expect(page.get_by_text("Study",exact=True)).to_have_count(0,timeout=8000)
            print("Unpair removed the device from the server and local disk.")
        browser.close()
