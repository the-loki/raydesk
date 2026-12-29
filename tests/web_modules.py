"""Run fast deterministic ES module interface tests for web/workbench.js, web/input_channel.js, and web/transfer_protocol.js."""
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import shutil
import subprocess as sp
import sys
import threading

ROOT = Path(__file__).resolve().parent.parent


class QuietHandler(SimpleHTTPRequestHandler):
    extensions_map = {
        **SimpleHTTPRequestHandler.extensions_map,
        ".js": "text/javascript; charset=utf-8",
        ".mjs": "text/javascript; charset=utf-8",
    }

    def log_message(self, _fmt, *_args):
        pass


def run_with_chromium():
    from playwright.sync_api import sync_playwright

    handler = partial(QuietHandler, directory=str(ROOT))
    httpd = ThreadingHTTPServer(("127.0.0.1", 0), handler)
    port = httpd.server_address[1]
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    try:
        with sync_playwright() as pw:
            browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
            try:
                page = browser.new_page()
                page.goto(f"http://127.0.0.1:{port}/tests/", wait_until="domcontentloaded")
                count = page.evaluate(
                    "async () => (await import('/tests/web_modules.mjs')).runAllModuleTests()"
                )
                print(f"Passed {count} deterministic web module tests in Chromium ES runtime.")
            finally:
                browser.close()
    finally:
        httpd.shutdown()


def main():
    playwright_node = Path("/opt/qa/lib/python3.11/site-packages/playwright/driver/node")
    node = shutil.which("node") or (str(playwright_node) if playwright_node.exists() else None)
    if node:
        sp.run([node, str(ROOT / "tests" / "web_modules.mjs")], check=True)
        return
    run_with_chromium()


if __name__ == "__main__":
    main()
