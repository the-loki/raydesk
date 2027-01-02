"""Exercise Chromium and GPUI with Xfce and MATE desktop sessions."""
from pathlib import Path
import os
import subprocess as sp
import sys
import time
from PIL import ImageGrab
from playwright.sync_api import expect, sync_playwright

from browser_page import close_session_menu, enroll, open_session_menu, open_session_popover
from gpui_driver import launch_gpui, xdo
from gpui_probes import is_dominant_channel
from harness import (
    ART,
    host,
    network,
    process,
    register_host_code,
    server,
    wait_for,
    x11_display,
)

desktop = sys.argv[1]
work = Path.home()
session, wm, editor = {
    "xfce": ("xfce4-session","Xfwm4",["mousepad","--disable-server"]),
    "mate": ("mate-session","Marco",["pluma"]),
}[desktop]


def wm_ready():
    return wm.lower() in sp.run(["wmctrl","-m"],capture_output=True,text=True).stdout.lower()


def window():
    try:
        return xdo("search","--onlyvisible","--name","Raydesk-notes.txt").splitlines()[-1]
    except (IndexError, sp.CalledProcessError):
        return None


def save(page, note, text):
    page.keyboard.press("Control+s")
    wait_for(lambda:note.read_text().rstrip("\n")==text,5)


def control(page, wid, note):
    connect = page.locator("article.machine").locator("button.connect").first
    expect(connect).to_be_enabled(timeout=12000)
    connect.click()
    page.wait_for_function("() => document.querySelector('video').videoWidth === 1280",timeout=14000)
    route="中继" if "--relay" in sys.argv else "直连"
    expect(page.locator("#route")).to_contain_text(route,timeout=500)
    video = page.locator("video")
    area = video.bounding_box()
    geo = dict(s.split("=",1) for s in xdo("getwindowgeometry","--shell",wid).splitlines())
    left,top = int(geo["X"]),int(geo["Y"])
    x,y = left + int(geo["WIDTH"])//2, top + int(geo["HEIGHT"])//2
    scale = min(area["width"]/1280,area["height"]/900)
    page.mouse.click(area["x"]+area["width"]/2+(x-640)*scale,
                     area["y"]+area["height"]/2+(y-450)*scale)
    def aligned():
        pos=dict(s.split("=",1) for s in xdo("getmouselocation","--shell").splitlines())
        return abs(int(pos["X"])-x)<=2 and abs(int(pos["Y"])-y)<=2
    wait_for(aligned)
    page.keyboard.press("Control+a")
    page.keyboard.type("raydesk",delay=15)
    save(page,note,"raydesk")
    page.keyboard.press("Control+a")
    text = "剪贴板 → "+desktop
    page.evaluate("""text=>{
        const data=new DataTransfer()
        data.setData('text/plain',text)
        document.querySelector('video').dispatchEvent(new ClipboardEvent('paste',
            {bubbles:true,cancelable:true,clipboardData:data}))
    }""",text)
    wait_for(lambda:text in sp.run(["xclip","-selection","clipboard","-out"],capture_output=True,text=True).stdout,4)
    page.wait_for_timeout(350)
    save(page,note,text)
    page.evaluate("navigator.clipboard.writeText('local only')")
    # Until then, the same contents may come from a clipboard manager.
    page.wait_for_timeout(1200)
    for command in ("Control+c","Control+x"):
        page.keyboard.press("Control+a")
        page.keyboard.press(command)
        page.keyboard.type("abc",delay=15)
        save(page,note,"abc")
        page.keyboard.press("Control+a")
        page.keyboard.press("Control+v")
        page.wait_for_timeout(250)
        save(page,note,text)
        wait_for(lambda: page.evaluate("navigator.clipboard.readText()") == text)
    page.keyboard.press("Control+a")
    page.keyboard.press("Control+c")
    open_session_popover(page, "clipboard")
    page.get_by_role("button",name="从对方取回",exact=True).click()
    expect(page.locator("#file-status")).to_have_text("已复制到本机")
    assert page.evaluate("navigator.clipboard.readText()")==text
    close_session_menu(page)
    page.screenshot(path=ART/f"{desktop}-editor.png")
    if "--handoff" in sys.argv:
        from handoff import upload
        upload(page,work,note,wid,desktop)
    open_session_menu(page)
    page.get_by_role("button",name="断开连接",exact=True).click()
    print(desktop,wm,editor[0],"click, typing, Unicode paste, save, copy and disconnect passed.")


def web(url):
    note=work/"Raydesk-notes.txt"
    note.write_text("Raydesk")
    with process(*editor,note), sync_playwright() as pw:
        wid=wait_for(window,12)
        xdo("windowactivate","--sync",wid)
        browser=pw.chromium.launch(executable_path="/usr/bin/chromium",headless=True)
        page=browser.new_page(viewport={"width":1370,"height":970},permissions=["clipboard-read","clipboard-write"])
        code=enroll(page,url)
        with host(work,url,code):
            control(page,wid,note)
            if "--handoff" in sys.argv:
                from handoff import resume
                resume(url,work,note,desktop)
        browser.close()


def native(url):
    code = register_host_code(url)
    local = os.environ["DISPLAY"]
    os.environ["VK_ICD_FILENAMES"] = "/dev/null"
    with x11_display(":91", "800x600x24"):
        os.environ["DISPLAY"] = ":91"
        with process(
            sys.executable, "tests/surface.py", env={"TEST_PASTED": str(work / "paste")}
        ), host(work, url, code):
            os.environ["DISPLAY"] = local
            with launch_gpui(work, url) as drv:
                drv.xdo("windowactivate", "--sync", drv.wid)
                probe = drv.canvas_point(0.4, 0.6)

                def color(channel):
                    rgb = drv.window_pixel(*probe)
                    return is_dominant_channel(rgb, channel, high=150, low=125)

                wait_for(lambda: color(2), 12)
                drv.capture(ART / f"{desktop}-gpui.png")
                drv.click_canvas()
                wait_for(lambda: color(1), 4)
                drv.xdo("key", "x")
                wait_for(lambda: color(0), 4)
                text = ("GPUI " + desktop + " 复制粘贴").encode()
                sp.run(
                    ["xclip", "-selection", "clipboard", "-in", "-target", "UTF8_STRING"],
                    input=text,
                    check=True,
                    stdout=sp.DEVNULL,
                    stderr=sp.DEVNULL,
                )
                drv.xdo("key", "ctrl+v")
                wait_for(lambda: (work / "paste").exists() and (work / "paste").read_bytes() == text)
                drv.disconnect_shortcut(desktop="GNOME")
                wait_for(drv.hub_is_visible, 4)
                time.sleep(0.6)
                drv.capture(ART / f"{desktop}-home.png")
                print(desktop, wm, "GPUI click, keyboard, clipboard paste and disconnect passed.")


with process(session) as environment:
    try:
        wait_for(wm_ready,20)
        time.sleep(1.5)
        with network(work) as ice, server(work,ice) as url:
            (native if "--native" in sys.argv else web)(url)
    except Exception:
        ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).save(ART/f"{desktop}-failure.png")
        raise
