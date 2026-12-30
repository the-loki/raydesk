"""Check approval and stopping a foreground CLI with an open input pipe."""
from pathlib import Path
import signal
import subprocess as sp
import sys
import tempfile

from playwright.sync_api import expect, sync_playwright

from browser_page import enroll, open_session_menu, pixel
from harness import pair_host, process, server, wait_for


with tempfile.TemporaryDirectory() as tmp, sync_playwright() as pw:
    work = Path(tmp)
    browser = pw.chromium.launch(executable_path="/usr/bin/chromium",headless=True)
    with server(work) as url, process(sys.executable,"tests/surface.py"):
        page = browser.new_page()
        app = pair_host(work,url,enroll(page,url))
        log = work/"host.log"
        with log.open("w") as out, process(*app,"run",stdin=sp.PIPE,stderr=out) as endpoint:
            def request(n):
                wait_for(lambda:log.read_text().count("已上线") >= n)
                connect = page.get_by_role("button",name="连接",exact=True).first
                expect(connect).to_be_enabled(timeout=8000)
                connect.click()
                wait_for(lambda:log.read_text().count("输入 yes") >= n)
                page.wait_for_timeout(200)
                assert page.locator("video").evaluate("v=>!v.srcObject")

            def answer(line):
                endpoint.stdin.write(line)
                endpoint.stdin.flush()

            request(1)
            answer(b"no\n")
            expect(page.locator("#session")).to_be_hidden()
            # An answer typed after the decision is not consent for a future session.
            answer(b"yes\n")
            request(2)
            answer(b"yes\n")
            pixel(page,2)
            page.locator("video").click()
            pixel(page,1)
            open_session_menu(page)
            page.get_by_role("button",name="断开",exact=True).click()
            request(3)
            open_session_menu(page)
            page.get_by_role("button",name="断开",exact=True).click()
            wait_for(lambda:log.read_text().count("已上线") >= 4)
            answer(b"yes\n")
            request(4)
            endpoint.send_signal(signal.SIGINT)
            assert endpoint.wait(timeout=2)==0
            expect(page.locator("#session")).to_be_hidden()
            print("Terminal rejection, single approval and Ctrl+C during a pending request passed.")
    browser.close()
    with log.open("w") as out, process(*app,"run","--unattended",stderr=out) as endpoint:
        wait_for(lambda:"连接结束" in log.read_text())
        endpoint.send_signal(signal.SIGINT)
        assert endpoint.wait(timeout=1)==0
        print("Ctrl+C also stopped the unattended host while waiting to retry.")
