"""Drive organization and remembered-machine management in the native UI."""
import subprocess as sp
import tempfile
import time
from browser import BIN, process, server, sync_playwright, wait_for
from native import screenshot, xdo
from pathlib import Path


def click(x, y):
    xdo("mousemove", "--window", wid, x, y, "click", 1)
    time.sleep(.35)


def read_code():
    def read():
        r = sp.run(["xclip", "-selection", "clipboard", "-out"], capture_output=True, timeout=2)
        return r.stdout.decode().strip() if len(r.stdout.strip()) == 43 else None
    xdo("key", "ctrl+c")
    result = wait_for(read, 3)
    xdo("key", "Escape")
    return result


with tempfile.TemporaryDirectory() as folder, sync_playwright() as pw:
    work = Path(folder)
    with server(work) as url, process(BIN / "raydesk", env={"RAYDESK_SERVER":url, "HOME":folder}) as app:
        def register(name):
            api = pw.request.new_context(base_url=url)
            assert api.post("/api/register", data={"name": name, "password": "test-passphrase-long"}).ok
            return api

        owner = register("alice")
        member = register("bobby")

        def orgs():
            return owner.get("/api/me").json()["orgs"]

        def window():
            assert app.poll() is None
            try:
                return xdo("search", "--onlyvisible", "--name", "Raydesk").splitlines()[0]
            except (sp.CalledProcessError, IndexError):
                return None

        wid = wait_for(window, 18)
        xdo("windowfocus", "--sync", wid)
        time.sleep(1.5)
        xdo("type", "alice")
        xdo("key", "Tab")
        xdo("type", "test-passphrase-long")
        xdo("key", "Return")
        time.sleep(.9)
        screenshot("home")
        click(945, 50)
        screenshot("pairing-code")
        code = read_code()
        assert owner.post("/api/pair", data={"name":"Laptop","code":code}).ok
        time.sleep(3.3)
        screenshot("managed")
        click(870, 168)
        xdo("key", "ctrl+a")
        xdo("type", "Library")
        xdo("key", "Return")
        wait_for(lambda: orgs()[0]["devices"][0]["name"] == "Library", 3)
        click(964, 168)
        screenshot("forget")
        click(681, 413)
        wait_for(lambda: not orgs()[0]["devices"], 3)
        print("Native pairing code, rename and removal passed.")
        click(105, 547)
        screenshot("organization")
        click(825, 50)
        xdo("type", "Graphics")
        xdo("key", "Return")
        wait_for(lambda: len(orgs()) == 2, 3)
        time.sleep(.4)
        screenshot("created")
        click(942, 122)
        invite = read_code()
        assert member.post("/api/join", data={"code":invite}).ok
        time.sleep(3.4)
        screenshot("members")
        click(950, 272)
        click(681, 413)
        wait_for(lambda: len(orgs()[1]["members"]) == 1, 4)
        print("Native organization, invitation and revocation passed.")
        code = member.post("/api/orgs/2/invites").json()["code"]
        click(949, 50)
        xdo("type", "--delay", "3", "--", code)
        xdo("key", "Return")
        wait_for(lambda: len(orgs()) == 3, 5)
        assert next(o for o in orgs() if o["id"]==2)["role"]=="member"
        print("Native join passed.")
