"""Real browser, server and isolated Linux desktop. Run inside the test image."""
from pathlib import Path
import subprocess as sp
import sys
import tempfile

from playwright.sync_api import expect, sync_playwright

from browser_input import delayed_drag, delayed_input, delayed_wheel, letterbox, lost_final_move
from browser_page import (
    close_session_menu,
    enroll,
    exchange_clipboard,
    exchange_files,
    open_session_menu,
    open_session_popover,
    pixel,
)
from harness import ART, host, network, process, server, verify_assets, wait_for


def resize_desktop(page):
    from Xlib import display
    from Xlib.ext import randr
    remote = display.Display()
    root = remote.screen().root
    resources = root.xrandr_get_screen_resources()
    crtc = resources.crtcs[0]
    # Xvfb has only one output mode. Detach it while resizing the live root.
    result = remote.xrandr_set_crtc_config(crtc, resources.config_timestamp, 0, 0, 0, randr.Rotate_0, [])
    assert result.status == 0
    for w, h in [(640,360), (800,600)]:
        root.xrandr_set_screen_size(w, h, w//4, h//4)
        assert root.get_geometry().width == w
        page.wait_for_function("""([w,h])=>{
            const video = document.querySelector('video')
            return video.videoWidth === w && video.videoHeight === h
        }""", arg=[w,h], timeout=5000)
        page.locator("video").click()
        def centered():
            p = root.query_pointer()
            return abs(p.root_x-w/2) < 2 and abs(p.root_y-h/2) < 2
        wait_for(centered,2)
        pixel(page,1)
        page.keyboard.press("x")
        pixel(page,0)
    resources = root.xrandr_get_screen_resources()
    result = remote.xrandr_set_crtc_config(crtc, resources.config_timestamp, 0, 0,
                                           resources.modes[0].id, randr.Rotate_0, resources.outputs)
    assert result.status == 0
    remote.close()
    print("Live X11 resolution change preserved video, keyboard and pointer alignment.")


def operate(page,work):
    connect = page.locator("article.machine").get_by_role("button", name="连接", exact=True).first
    expect(connect).to_be_enabled(timeout=8000)
    page.screenshot(path=ART/"devices.png")
    connect.click()
    pixel(page,2)
    page.locator("video").click()
    pixel(page,1)
    page.keyboard.press("x")
    pixel(page,0)
    route="中继" if "--relay" in sys.argv else "直连"
    expect(page.locator("#route")).to_contain_text(route)
    print("Selected ICE path",page.locator("#route").text_content())
    page.screenshot(path=ART/("relay.png" if "--relay" in sys.argv else "session.png"))
    print("Real video, click and key feedback passed.")
    open_session_menu(page)
    page.get_by_role("button",name="全屏",exact=True).click()
    page.wait_for_function("() => document.fullscreenElement === document.getElementById('session')")
    page.mouse.move(700,400)
    page.wait_for_function("""() => {
        const r = document.querySelector('video').getBoundingClientRect()
        const s = document.getElementById('session')
        return r.top===0 && r.height===innerHeight && r.width===innerWidth &&
            s.dataset.menu==='closed' && s.dataset.fullscreen==='true'
    }""",timeout=3000)
    open_session_menu(page)
    page.get_by_role("button",name="退出全屏",exact=True).click(timeout=3000)
    page.wait_for_function("() => !document.fullscreenElement")
    print("Full screen browser video and floating session menu passed.")
    resize_desktop(page)
    delayed_input(page,work)
    lost_final_move(page)
    delayed_drag(page,work)
    letterbox(page,work)
    delayed_wheel(page,work)
    exchange_files(page,work)
    exchange_clipboard(page,work)
    # An OS clipboard permission decision may finish long after disconnect.
    open_session_popover(page, "clipboard")
    sp.run(["xclip","-selection","clipboard","-in","-target","UTF8_STRING"],
           input=b"pending remote clipboard", stdout=sp.DEVNULL, stderr=sp.DEVNULL, check=True)
    page.evaluate("""() => {
        navigator.clipboard.writeText = () => new Promise((_,reject) => {
            window.denyWrite = () => reject(new DOMException("denied","NotAllowedError"))
        })
    }""")
    page.get_by_role("button", name="取回剪贴板", exact=True).click()
    page.wait_for_function("() => !!window.denyWrite")
    close_session_menu(page)
    from Xlib import display
    remote=display.Display()
    page.locator("video").focus()
    page.keyboard.down("a")
    wait_for(lambda:remote.query_keymap()[4]&64)
    page.evaluate("document.getElementById('end').click()")
    wait_for(lambda:not remote.query_keymap()[4]&64)
    remote.close()
    page.keyboard.up("a")
    page.evaluate("window.denyWrite()")
    page.wait_for_timeout(180)
    assert not page.locator("#clip-text").input_value()
    assert not page.locator("#file-status").text_content()
    print("Late clipboard decisions cannot restore content after disconnect.")
    expect(page.get_by_role("heading",name="电脑",exact=True)).to_be_visible()


def main():
    with tempfile.TemporaryDirectory() as temp, sync_playwright() as pw:
        work=Path(temp)
        with network(work) as settings, server(work, settings) as url:
            verify_assets(url)
            browser=pw.chromium.launch(executable_path="/usr/bin/chromium",headless=True)
            context=browser.new_context(viewport={"width":1380,"height":870},permissions=["clipboard-read","clipboard-write"])
            page=context.new_page()
            errors=[]
            page.on("pageerror",lambda err:errors.append(str(err)))
            page.on("console",lambda msg:print("browser",msg.text) if msg.type in ("warning","error") else None)
            page.set_default_timeout(5000)
            try:
                code=enroll(page,url)
                assert code and not errors,errors
                print("Browser registration, login and pairing passed.")
                with process(sys.executable, "tests/surface.py", env={"TEST_PASTED": str(work/"pasted")}), host(work,url,code) as service:
                    assert service.poll() is None
                    try:
                        operate(page,work)
                    except Exception:
                        print("File status",page.locator("#file-status").text_content())
                        page.screenshot(path=ART/"failure.png")
                        raise
                    assert not errors,errors
            finally:
                page.screenshot(path=ART/"last.png")
                browser.close()


if __name__=="__main__":
    main()
