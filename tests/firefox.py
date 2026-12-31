"""Receive a desktop on Firefox without a WebRTC H.264 plugin."""
from pathlib import Path
import subprocess as sp
import sys
import tempfile

from playwright.sync_api import expect, sync_playwright

from browser_input import delayed_drag, delayed_wheel, letterbox
from browser_page import enroll, exchange_files, open_session_menu, pixel
from harness import ART, host, network, process, server


def control(page, work):
    connect = page.locator("article.machine").get_by_role("button", name="连接", exact=True).first
    expect(connect).to_be_enabled(timeout=8000)
    connect.click()
    pixel(page, 2)
    page.locator("video").click()
    pixel(page, 1)
    page.keyboard.press("x")
    pixel(page, 0)
    print("Firefox video, pointer and keyboard passed.")
    route = "中继" if "--relay" in sys.argv else "直连"
    expect(page.locator("#route")).to_contain_text(route, timeout=5000)
    page.screenshot(path=ART/"firefox.png")
    delayed_drag(page,work)
    letterbox(page,work)
    delayed_wheel(page,work)
    exchange_files(page,work)
    # Firefox asks before it opens the clipboard, and nobody answers here.
    page.evaluate("""() => {
        for (const name of ['read', 'readText']) {
            navigator.clipboard[name] = () => Promise.reject(new DOMException('denied', 'NotAllowedError'))
        }
    }""")
    open_session_menu(page)
    page.get_by_role("button", name="发送剪贴板", exact=True).click()
    text = "火狐测试 • Firefox"
    page.locator("#clip-text").fill(text)
    page.locator("#send-text").click()
    expect(page.locator("#file-status")).to_have_text("已更新远端剪贴板")
    assert sp.check_output(["xclip","-selection","clipboard","-out","-t","UTF8_STRING"]).decode() == text
    open_session_menu(page)
    page.get_by_role("button", name="断开", exact=True).click()
    expect(page.get_by_role("heading",name="电脑",exact=True)).to_be_visible()


with tempfile.TemporaryDirectory() as directory, sync_playwright() as pw:
    work = Path(directory)
    with network(work) as ice, server(work,ice) as url:
        browser = pw.firefox.launch()
        page = browser.new_page(viewport={"width":1380,"height":870})
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.on("console", lambda m: print(m.text) if m.type == "error" else None)
        code = enroll(page,url)
        print(browser.version, page.evaluate("RTCRtpReceiver.getCapabilities('video').codecs.map(c=>c.mimeType)"))
        with process(sys.executable, "tests/surface.py", env={"TEST_PASTED":str(work/"pasted")}), host(work,url,code):
            try:
                control(page,work)
            except Exception:
                print(page.locator("body").inner_text()[-280:], errors)
                page.screenshot(path=ART/"firefox-failure.png")
                raise
        browser.close()
        assert not errors, errors
        print("Firefox route, manual clipboard and disconnect passed.")
