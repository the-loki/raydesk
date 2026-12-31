import os
from pathlib import Path
import sys
import tempfile

from playwright.sync_api import expect, sync_playwright

from browser_page import enroll, exchange_clipboard, open_session_menu, pixel
from harness import ART, host, network, process, server, wait_for

with tempfile.TemporaryDirectory() as tmp, sync_playwright() as pw:
    work=Path(tmp)
    events=work/"events"
    with network(work) as settings, server(work, settings) as url, process(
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
                button=page.locator("article.machine").get_by_role("button", name="连接", exact=True).first
                expect(button).to_be_enabled(timeout=8000)
                button.click()
                pixel(page,2)
                width,height=page.locator("video").evaluate("v=>[v.videoWidth,v.videoHeight]")
                page.locator("video").click()
                pixel(page,1)
                assert f"click {width//2} {height//2}" in events.read_text(), events.read_text()
                page.keyboard.press("x")
                pixel(page,0)
                page.keyboard.press("Shift+a")
                wait_for(lambda:"key A" in events.read_text(),3)
                print("Wayland video, pointer and keyboard including shift passed.",width,height)
                exchange_clipboard(page,work,wayland=True)
                open_session_menu(page)
                page.get_by_role("button",name="断开",exact=True).click()
        finally:
            print(events.read_text())
            page.screenshot(path=ART/"wayland.png")
            browser.close()
