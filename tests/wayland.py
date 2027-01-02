import os
from pathlib import Path
import sys
import tempfile
import time

from playwright.sync_api import sync_playwright

from browser_page import check_input, connect, disconnect, enroll, exchange_clipboard, pixel
from harness import ART, host, network, process, server, wait_for

with tempfile.TemporaryDirectory() as tmp, sync_playwright() as pw:
    work=Path(tmp)
    events=work/"events"
    with network() as settings, server(work, settings) as url, process(
        sys.executable,"tests/wayland_surface.py",events,env={"GDK_BACKEND":"wayland"}
    ) as surface:
        wait_for(events.exists)
        browser=pw.chromium.launch(executable_path="/usr/bin/chromium",headless=True,env={
            k:v for k,v in os.environ.items() if k!="WAYLAND_DISPLAY"
        })
        try:
            page=browser.new_page(permissions=["clipboard-read","clipboard-write"])
            page.set_default_timeout(5000)
            code=enroll(page,url)
            with host(work,url,code):
                connect(page)
                pixel(page,2)
                # Emulated devices take over after a moment, where there are any.
                time.sleep(1.5)
                width,height=page.locator("video").evaluate("v=>[v.videoWidth,v.videoHeight]")
                check_input(page)
                assert f"click {width//2} {height//2}" in events.read_text(), events.read_text()
                page.mouse.wheel(0,100)
                wait_for(lambda:"scroll down" in events.read_text(),3)
                page.keyboard.press("Shift+a")
                wait_for(lambda:"key A" in events.read_text(),3)
                print("Wayland video, pointer and keyboard including shift passed.",width,height)
                exchange_clipboard(page,work,wayland=True)
                disconnect(page)
        finally:
            print(events.read_text())
            page.screenshot(path=ART/"wayland.png")
            browser.close()
