"""Exercise a real Chromium writable stream, including slow storage and retry."""
import hashlib
from pathlib import Path
import sys
import tempfile

from playwright.sync_api import expect, sync_playwright

from browser_page import enroll, open_session_inbox, pixel
from harness import host, network, process, server

NAME = "大文件.dat"


def exercise(page, work):
    connect = page.locator("article.machine").get_by_role("button", name="连接", exact=True).first
    expect(connect).to_be_enabled(timeout=8000)
    connect.click()
    pixel(page, 2)
    source = work / NAME
    digest = hashlib.sha256()
    with source.open("wb") as f:
        for i in range(65):
            block = bytes([i])*1024**2
            digest.update(block)
            f.write(block)
        digest.update(b"tail")
        f.write(b"tail")

    open_session_inbox(page)
    page.get_by_label("发送文件", exact=True).set_input_files(source)
    status = page.locator("#file-status")
    expect(status).to_have_text("已发送 " + NAME, timeout=60000)
    with (work/"inbox"/NAME).open("rb") as f:
        assert hashlib.file_digest(f, "sha256").digest() == digest.digest()
    # Keep the OS picker outside automation, write to a real origin-private file.
    page.evaluate("""async () => {
        const dir = await navigator.storage.getDirectory()
        window.showSaveFilePicker = async ({suggestedName}) => {
            window.file = await dir.getFileHandle(suggestedName, {create:true})
            return {createWritable:async () => {
                const writer = await window.file.createWritable()
                let first = true
                const write = writer.write.bind(writer)
                writer.write = async data => {
                    if (window.fullDisk) throw new DOMException("disk full", "QuotaExceededError")
                    if (first) {
                        first = false
                        await new Promise(resolve=>setTimeout(resolve,2000))
                    }
                    return write(data)
                }
                return writer
            }}
        }
    }""")
    download = page.get_by_role("button", name="下载 " + NAME)
    download.click()
    page.locator("video").click()
    pixel(page, 1)
    page.keyboard.press("x")
    pixel(page, 0)
    page.wait_for_function("""() => {
        const s = document.querySelector('#file-status').textContent
        return s && !s.startsWith('已发送') && !s.startsWith('正在接收')
    }""", timeout=60000)
    assert status.text_content() == "已接收 " + NAME, status.text_content()
    result = page.evaluate("""async () => {
        const data = await window.file.getFile()
        const sha = await crypto.subtle.digest('SHA-256', await data.arrayBuffer())
        return [data.name,data.size,[...new Uint8Array(sha)]]
    }""")
    assert result == [NAME,source.stat().st_size,list(digest.digest())]
    open_session_inbox(page)
    page.evaluate("window.fullDisk = true")
    download.click()
    expect(status).to_have_text("disk full", timeout=6000)
    # The failed replacement must leave the previous file and channel usable.
    assert page.evaluate("window.file.getFile().then(f=>f.size)") == source.stat().st_size
    tiny = work/"inbox"/"second.txt"
    tiny.write_text("after the error")
    page.locator("#reload-files").click()
    small = page.get_by_role("button", name="下载 second.txt")
    expect(small).to_be_visible(timeout=3500)
    tiny.write_text("a file that grew after the listing")
    small.click()
    expect(status).to_have_text("文件已更改，请刷新列表")
    page.locator("#reload-files").click()
    with page.expect_download(timeout=3000) as event:
        small.click()
    assert event.value.path().read_bytes() == tiny.read_bytes()
    page.get_by_role("button", name="断开", exact=True).click()
    print("Chromium 65 MiB upload, slow writable stream, keyboard, content and retry checks passed.")


with tempfile.TemporaryDirectory() as directory, sync_playwright() as pw:
    work = Path(directory)
    with network(work) as settings, server(work, settings) as url:
        browser = pw.chromium.launch(executable_path="/usr/bin/chromium")
        page = browser.new_page(viewport={"width":1380,"height":870})
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.on("console", lambda m: print(m.text) if m.type == "error" else None)
        code = enroll(page,url)
        with process(sys.executable, "tests/surface.py"), host(work,url,code):
            exercise(page,work)
        assert not errors,errors
        browser.close()
