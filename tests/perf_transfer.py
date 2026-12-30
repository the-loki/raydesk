"""A file exchange that runs beside the measured session."""
import os
import subprocess as sp
import sys
import time

from playwright.sync_api import expect

from browser_page import close_session_menu, open_session_inbox
from harness import wait_for


class BackgroundFile:
    """Exchange real bytes with the unmodified application while input timing is running."""
    def __init__(self, work):
        self.download="--download" in sys.argv
        self.mode="download" if self.download else "upload"
        self.source=(work/"inbox" if self.download else work)/"payload.dat"
        self.source.parent.mkdir(exist_ok=True)
        self.mib=int(os.getenv("TRANSFER_MIB","8"))
        with self.source.open("wb") as f:
            for _ in range(self.mib):
                f.write(bytes(range(256))*4096)
        self.dest=(work/"Raydesk" if self.download else work/"inbox")/self.source.name
        self.started=None

    def web(self,page):
        open_session_inbox(page)
        page.locator("#reload-files").wait_for()
        if self.download:
            button=page.get_by_role("button",name="下载 payload.dat")
            expect(button).to_be_enabled()
            self.started=time.time()
            button.click()
        else:
            self.started=time.time()
            page.locator("#upload").set_input_files(self.source)
        close_session_menu(page)
        page.locator("video").focus()

    def desktop(self, drv, env):
        if self.download:
            drv.open_session_inbox(pause=0.5)
            self.started = time.time()
            drv.download_inbox_row(0)
            drv.close_session_menu(pause=0)
        else:
            sp.run(
                ["xclip", "-selection", "clipboard", "-in", "-target", "text/uri-list"],
                input=(self.source.as_uri() + "\r\n").encode(),
                env=env,
                stdout=sp.DEVNULL,
                stderr=sp.DEVNULL,
                check=True,
            )
            self.started = time.time()
            drv.xdo("key", "ctrl+v")

    def verify(self,data):
        wait_for(self.dest.exists,60)
        assert self.dest.read_bytes()==self.source.read_bytes()
        elapsed=self.dest.stat().st_mtime-self.started
        assert elapsed>0
        during=[rt for rt,sent in zip(data["rt"],data["sentAt"]) if sent<self.started+elapsed]
        assert during,"No key overlapped file transfer"
        data.update(transfer=self.mode,transferBytes=self.source.stat().st_size,
                    transferSeconds=elapsed,transferSamples=len(during),transferRt=during)
        print(f"{self.mode}: verified {self.mib} MiB in {elapsed:.2f}s with {len(during)} overlapping keys")
