"""Opens the measured session in a browser or in the desktop controller."""
from contextlib import contextmanager, nullcontext
from pathlib import Path
import json
import os
import re
import subprocess as sp
import sys
import time

from playwright.sync_api import expect, sync_playwright

from gpui_driver import GpuiDriver
from harness import ART, BIN, DEFAULT_PASSWORD, process, sway_compositor, x11_display
from perf_observe import finish_usage, interrupt_link, observe, start_usage
from perf_options import (
    COUNT,
    IDLE,
    SCALED,
    WINDOW,
    FIREFOX,
    SWAY_VIEWER,
    OUTAGE,
    PORTAL,
    SIZE,
    WIDTH,
    HEIGHT,
)
from results import decoder_rates


@contextmanager
def viewer_screen(env, extra=0):
    high = "--xorg120" in sys.argv
    if high:
        assert SIZE == "1920x1080"
    with x11_display(":92", f"{WIDTH}x{HEIGHT + extra}x24", high_hz=high, env=env):
        yield "Xorg 120 Hz" if high else "Xvfb"


def browser(url,transfer):
    headed="--headed" in sys.argv
    env=dict(os.environ)
    if headed: env["DISPLAY"]=":92"
    measure_display="--xorg120" in sys.argv or "--refresh" in sys.argv
    if measure_display:assert headed and not FIREFOX and not IDLE
    server=viewer_screen(env,190) if headed else nullcontext()
    with server as screen, sync_playwright() as pw:
        if FIREFOX:
            driver=pw.firefox.launch(headless=not headed,env=env)
        else:
            driver=pw.chromium.launch(executable_path="/usr/bin/chromium",headless=not headed,env=env,
                args=["--window-position=0,0",f"--window-size={WIDTH},{HEIGHT+190}","--disable-background-timer-throttling","--disable-renderer-backgrounding"])
        page=driver.new_page(viewport={"width":WIDTH,"height":HEIGHT+60})
        page.add_init_script("""window.RTCPeerConnection = class extends RTCPeerConnection {
            constructor(options) {super(options); window.measured=this}
        }""")
        if OUTAGE:
            page.add_init_script("""{
                const send = RTCDataChannel.prototype.send
                window.refreshRequests = 0
                RTCDataChannel.prototype.send = function(message) {
                    if (this.label === 'pointer' && message === '{"type":"refresh"}') ++window.refreshRequests
                    return send.call(this, message)
                }
            }""")
        page.goto(url)
        page.get_by_label("用户名",exact=True).fill("alice")
        page.get_by_label("密码",exact=True).fill("test-passphrase-long")
        page.get_by_role("button",name="登录",exact=True).click()
        page.get_by_role("button",name="连接",exact=True).first.click(timeout=15000)
        if PORTAL:
            from portal_dialog import choose
            choose(True)
        route="中继" if "--relay" in sys.argv else "直连"
        expect(page.locator("#route")).to_contain_text(route,timeout=15000)
        page.wait_for_function("([w,h])=>{const v=document.querySelector('video');return v.videoWidth===w && v.videoHeight===h}",arg=[WIDTH,HEIGHT])
        if not IDLE:page.wait_for_timeout(2000)
        if headed:
            page.locator("video").focus()
            wid=sp.check_output(["xdotool","search","--onlyvisible","--name","Raydesk"],env=env).decode().splitlines()[-1]
            rect=page.locator("video").bounding_box()
            assert rect["width"]==WIDTH and rect["height"]>=HEIGHT, "expected a 1:1 viewport"
            sp.run(["xdotool","windowfocus",wid],env=env,check=True)
            download=page.expect_download(timeout=90000) if transfer and transfer.download else nullcontext()
            if measure_display:
                animation_hz=page.evaluate("""async () => {
                    const start=await new Promise(requestAnimationFrame)
                    let t
                    for (let i=0;i<100;i++) t=await new Promise(requestAnimationFrame)
                    return 100000/(t-start)
                }""")
            with download as event:
                data=observe("firefox" if FIREFOX else "chromium",begin=lambda:transfer.web(page) if transfer else None,
                             measured_page=page if measure_display else None)
            if measure_display:
                data.update(browserDisplay=screen,animationHz=animation_hz)
            if transfer:
                if event:
                    assert event.value.suggested_filename==transfer.source.name
                    transfer.dest=event.value.path()
                transfer.verify(data)
        else:
            if OUTAGE:page.expose_function("interruptLink",interrupt_link)
            meters=start_usage()
            data=page.evaluate(Path("tests/perf/browser.js").read_text(),COUNT)
            data["usage"]=finish_usage(meters)
        if OUTAGE:
            data["refreshRequests"]=page.evaluate("window.refreshRequests")
        page.screenshot(path=ART/"motion.png")
        driver.close()
        return data


@contextmanager
def controller_desktop(work, env):
    if not SWAY_VIEWER:
        yield env
        return
    with sway_compositor(work, ":92", WIDTH, HEIGHT, env=env) as wl_env:
        yield wl_env


def native(url, work, transfer):
    env = {
        **os.environ,
        "DISPLAY": ":92",
        "XDG_RUNTIME_DIR": str(work),
        "RAYDESK_SERVER": url,
        "HOME": str(work),
        "RAYDESK_RENDER_LOG": "1",
    }
    if "--vulkan" not in sys.argv and not SWAY_VIEWER:
        env["VK_ICD_FILENAMES"] = "/dev/null"
    with viewer_screen(env) as screen:
        log = work / "viewer.log"
        with controller_desktop(work, env) as desktop, log.open("w") as stream, process(
            BIN / "raydesk", env=desktop, stderr=stream
        ) as controller:
            drv = GpuiDriver(display=":92", size=(WIDTH, HEIGHT))
            wid = drv.wait_main_window(
                controller,
                timeout=15,
                compositor_exact_width=WIDTH if SWAY_VIEWER else None,
                focus=False,
            )
            drv.wid = wid
            drv.resize_window(WIDTH, HEIGHT, move_to=(0, 0), sync=False)
            drv.xdo("windowfocus", wid)
            time.sleep(1.4 if SWAY_VIEWER else 0.5)
            if SWAY_VIEWER:
                (socket,) = work.glob("sway-ipc.*.sock")
                (output,) = json.loads(
                    sp.check_output(["swaymsg", "-s", socket, "-r", "-t", "get_outputs"], env=env)
                )
                mode = output["current_mode"]
                assert (mode["width"], mode["height"]) == (WIDTH, HEIGHT)
            drv.login_keyboard("alice", DEFAULT_PASSWORD, settle=0)
            # Wait for the actual enabled Connect button, including under delayed signaling.
            try:
                drv.wait_connect_ready(row=0, timeout=15)
            except TimeoutError:
                drv.capture(ART / "controller-login-failed.png")
                raise
            if SCALED:
                drv.resize_window(WIDTH // 2, HEIGHT // 2 + 88)
            if WINDOW:
                drv.resize_window(1040, 712)
            drv.connect_first_keyboard()
            if PORTAL:
                from portal_dialog import choose

                choose(True)
            slow = "--slow-display" in sys.argv
            with process(sys.executable, "tests/perf/slow_display.py", env=env) if slow else nullcontext():
                data = observe(
                    "native",
                    controller.pid,
                    lambda: transfer.desktop(drv, env) if transfer else None,
                    window_size=drv.size,
                )
            if SWAY_VIEWER:
                data["swayRefreshHz"]=mode["refresh"]/1000
            if SWAY_VIEWER or "--xorg120" in sys.argv:
                data["outerDisplay"]=screen
            trace=log.read_text(errors="replace")
            data.update(decoder_rates(trace))
            decoders=re.findall(r"^Video decoder (\S+)$",trace,re.M)
            assert decoders,"Missing decoder for displayed frame"
            data["decoder"]=" → ".join(decoders)
            if os.getenv("RAYDESK_DECODER")=="nvdec":
                assert decoders==["NVDEC"], "Expected hardware decoding"
            if os.getenv("RAYDESK_DECODER")=="cpu":
                assert "NVDEC" not in decoders, "Expected software decoding"
            if transfer:
                transfer.verify(data)
            return data
