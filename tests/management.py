"""Drive organization and remembered-machine management in the native UI."""
import subprocess as sp
import os
from PIL import ImageGrab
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
                return xdo("search", "--onlyvisible", "--name", "^Raydesk$").splitlines()[0]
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
        xdo("key", "ctrl+k")
        time.sleep(.35)
        screenshot("command-palette")
        xdo("key", "Escape")
        time.sleep(.25)
        click(958, 44)
        screenshot("pairing-code")
        code = read_code()
        assert owner.post("/api/pair", data={"name":"Laptop","code":code}).ok
        time.sleep(3.3)
        screenshot("managed")
        click(810, 116)
        xdo("key", "ctrl+a")
        xdo("type", "Library")
        xdo("key", "Return")
        wait_for(lambda: orgs()[0]["devices"][0]["name"] == "Library", 3)
        click(882, 116)
        screenshot("forget")
        click(674, 406)
        wait_for(lambda: not orgs()[0]["devices"], 3)
        print("Native pairing code, rename and removal passed.")
        click(118, 562)
        screenshot("organization")
        click(860, 44)
        xdo("type", "Graphics")
        xdo("key", "Return")
        wait_for(lambda: len(orgs()) == 2, 3)
        time.sleep(.4)
        screenshot("created")
        click(944, 114)
        invite = read_code()
        assert member.post("/api/join", data={"code":invite}).ok
        time.sleep(3.4)
        screenshot("members")
        click(964, 250)
        click(674, 406)
        wait_for(lambda: len(orgs()[1]["members"]) == 1, 4)
        print("Native organization, invitation and revocation passed.")
        code = member.post("/api/orgs/2/invites").json()["code"]
        click(964, 44)
        xdo("type", "--delay", "3", "--", code)
        xdo("key", "Return")
        wait_for(lambda: len(orgs()) == 3, 5)
        assert next(o for o in orgs() if o["id"]==2)["role"]=="member"
        print("Native join passed.")

        def signed_out():
            geo = dict(s.split("=", 1) for s in xdo("getwindowgeometry", "--shell", wid).splitlines() if "=" in s)
            wx, wy = int(geo["X"]), int(geo["Y"])
            snap = ImageGrab.grab(xdisplay=os.environ["DISPLAY"])
            for dy in range(380, 580, 6):
                rgb = snap.getpixel((wx + 520, wy + dy))
                if rgb[0] < 65 and 75 < rgb[1] < 130 and rgb[2] > 205:
                    return True
            return False

        time.sleep(.4)
        click(138, 676)
        screenshot("change-password")
        new=" new passphrase for alice "
        xdo("type", "test-passphrase-long")
        xdo("key", "Tab")
        xdo("type", new)
        xdo("key", "Tab")
        xdo("type", new)
        xdo("key", "Return")
        wait_for(lambda: owner.get("/api/me").status == 401, 4)
        wait_for(signed_out, 3)
        xdo("type", new)
        xdo("key", "Return")
        wait_for(lambda: not signed_out(), 4)
        assert owner.post("/api/login",data={"name":"alice","password":new}).ok
        assert len(orgs()) == 3
        assert owner.post("/api/password",data={"currentPassword":new,"newPassword":"replaced passphrase"}).ok
        wait_for(signed_out, 6)
        print("Native password change, re-login and logout from another controller passed.")
