"""Exercise OS paste on different X displays for the browser and the shared desktop."""
from io import BytesIO
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile

from PIL import Image
from playwright.sync_api import expect, sync_playwright

from browser_page import (
    close_session_menu,
    enroll,
    open_session_inbox,
    open_session_menu,
    pixel,
)
from harness import host, network, process, server, wait_for, x11_display


def read(fmt, env=None):
    return sp.check_output(["xclip", "-selection", "clipboard", "-out", "-t", fmt],
                           env=env, stderr=sp.DEVNULL, timeout=5)


def exercise(page, work, viewer):
    connect = page.locator("article.machine").get_by_role("button", name="连接", exact=True).first
    expect(connect).to_be_enabled(timeout=10000)
    connect.click()
    pixel(page, 2)
    page.locator("video").click()
    pixel(page, 1)
    route = "中继" if "--relay" in sys.argv else "直连"
    expect(page.locator("#route")).to_contain_text(route, timeout=5000)
    windows = sp.check_output(["xdotool", "search", "--onlyvisible", "--name", "Raydesk"],
                              env=viewer, text=True)
    sp.run(["xdotool", "windowfocus", windows.splitlines()[-1]], env=viewer, check=True)
    page.locator("video").focus()
    pasted = work / "pasted"

    def key(shortcut):
        sp.run(["xdotool", "key", shortcut], env=viewer, check=True)

    def paste(fmt, data, remote=True):
        pasted.unlink(missing_ok=True)
        sp.run(["xclip", "-selection", "clipboard", "-in", "-t", fmt], input=data, env=viewer,
               check=True, stdout=sp.DEVNULL, stderr=sp.DEVNULL)
        assert read(fmt, viewer) == data
        key("ctrl+v")
        if remote:
            wait_for(pasted.exists, 8)
        assert read(fmt, viewer) == data

    text = "浏览器主控 · 独立剪贴板\n下一行".encode()
    paste("UTF8_STRING", text)
    assert pasted.read_bytes() == read("UTF8_STRING") == text
    pasted.unlink()
    key("ctrl+c")
    wait_for(lambda: read("UTF8_STRING") == b"remote selection")
    key("ctrl+v")
    wait_for(pasted.exists)
    assert pasted.read_bytes() == b"remote selection"
    wait_for(lambda: read("UTF8_STRING", viewer) == b"remote selection")

    # The field for text by hand is part of the page, so a paste into it stays there.
    page.evaluate("() => { navigator.clipboard.read = () => Promise.reject(new Error('closed')) }")
    open_session_menu(page)
    page.get_by_role("button", name="发送剪贴板", exact=True).click()
    local = page.locator("#clip-text")
    expect(local).to_be_focused()
    paste("UTF8_STRING", b"local draft", remote=False)
    expect(local).to_have_value("local draft")
    close_session_menu(page)
    assert read("UTF8_STRING") == b"remote selection" and not pasted.exists()

    png = BytesIO()
    Image.new("RGB", (71, 43), (17, 121, 246)).save(png, "PNG")
    paste("image/png", png.getvalue())
    image = Image.open(BytesIO(read("image/png"))).convert("RGB")
    assert image.size == (71, 43) and image.getpixel((5, 4)) == (17, 121, 246)

    files = [work / "样例 one.txt", work / "二进制.bin"]
    files[0].write_bytes(text)
    files[1].write_bytes(bytes(range(256)) * 257)
    # Firefox on X11 may expose only the first file of a URI list.
    page.evaluate("""() => {
        document.addEventListener('paste', e => {
            window.offered = [...e.clipboardData.files].map(f => f.name)
        }, {once:true, capture:true})
    }""")
    paste("text/uri-list", "".join(p.as_uri() + "\r\n" for p in files).encode())
    offered = page.evaluate("window.offered")
    names = [p.name for p in files]
    assert offered == names or ("--firefox" in sys.argv and offered == names[:1]), offered
    copies = [work / "inbox" / name for name in offered]
    assert read("text/uri-list").decode().splitlines() == [p.as_uri() for p in copies]
    for original, copy in zip(files, copies):
        assert original.read_bytes() == copy.read_bytes()
    expect(page.locator("#file-status")).to_have_text(f"已发送 {len(copies)} 个文件到远端剪贴板", timeout=1500)
    print("Files exposed by the system paste event", len(copies))

    open_session_inbox(page)
    page.get_by_label("发送文件", exact=True).set_input_files([
        {"name": "batch-" + p.name, "mimeType": "application/octet-stream", "buffer": p.read_bytes()}
        for p in files])
    for p in files:
        target = work / "inbox" / ("batch-" + p.name)
        wait_for(target.exists)
        assert target.read_bytes() == p.read_bytes()
    page.get_by_role("button", name="断开", exact=True).click()
    expect(page.get_by_role("heading", name="电脑", exact=True)).to_be_visible()
    print("Independent X11 text, remote copy, PNG, file paste and multi-file upload passed.")


with tempfile.TemporaryDirectory() as directory, sync_playwright() as pw:
    work = Path(directory)
    viewer = {**os.environ, "DISPLAY": ":92"}
    assert os.environ["DISPLAY"] != viewer["DISPLAY"]
    with x11_display(":92", "1480x980x24"):
        with network(work) as ice, server(work, ice) as url:
            if "--firefox" in sys.argv:
                browser = pw.firefox.launch(headless=False, env=viewer)
            else:
                browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=False, env=viewer)
            try:
                page = browser.new_page(viewport={"width": 1380, "height": 840})
                errors = []
                page.on("pageerror", lambda e: errors.append(str(e)))
                code = enroll(page, url)
                env = {"TEST_PASTED": str(work / "pasted")}
                with process(sys.executable, "tests/surface.py", env=env), host(work, url, code):
                    exercise(page, work, viewer)
                assert not errors, errors
            finally:
                browser.close()
