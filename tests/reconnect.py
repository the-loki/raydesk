"""Exercise many real sessions against an enrolled, continuously running host."""
from pathlib import Path
from statistics import median
import json
import os
import sys
import subprocess as sp
import tempfile
import time

from browser import ART, enroll, expect, host, network, pixel, process, server, sync_playwright, wait_for
from usage import Usage, named


def sample(pids):
    meters = {role: Usage([pid]) for role, pid in pids.items()}
    time.sleep(.35)
    result = {role: meter.report() for role,meter in meters.items()}
    for role, pid in pids.items():
        root = Path(f"/proc/{pid}")
        result[role]["handles"] = len(list((root/"fd").iterdir()))
        result[role]["threads"] = len(list((root/"task").iterdir()))
        if result[role]["pssMiB"] is not None:
            for line in (root/"smaps_rollup").read_text().splitlines():
                if line.startswith("Pss_Anon:"):
                    result[role]["anonymousMiB"] = round(int(line.split()[1])/1024,1)
    return result


def exercise(endpoint, session, **extra):
    server_pid, = named("raydesk-server")
    pids = {"host":endpoint.pid, "server":server_pid, **extra}
    cycles = int(os.environ.get("CYCLES","12"))
    assert cycles >= 3
    report = {"waiting":sample(pids), "sessions":[]}
    if "controller" in extra:
        report["hostSize"] = os.getenv("HOST_SIZE","800x600")
    print("Ready without an active controller", report["waiting"])
    for n in range(cycles):
        assert endpoint.poll() is None
        first_ms = session(n)
        time.sleep(.6)
        info = sample(pids)
        print(n + 1, first_ms, "ms to first picture", info["host"])
        report["sessions"].append({"connectMs":first_ms,**info})
    for role in pids:
        baseline = report["sessions"][1][role]
        last = report["sessions"][-1][role]
        if role != "server":
            assert last["handles"] <= baseline["handles"] + 2, (role,baseline,last)
        assert last["threads"] <= baseline["threads"] + 4, (role,baseline,last)
    return report


def verify(report):
    suffix = "-native" if "controller" in report["waiting"] else ""
    if report.get("hostSize","800x600") != "800x600":
        suffix += "-" + report["hostSize"]
    if "--relay" in sys.argv:suffix+="-relay"
    target = ART / f"reconnect{suffix}.json"
    target.write_text(json.dumps(report,indent=2)+"\n")
    # Compare HTTP descriptors with both clients closed, outside their keep-alive pools.
    before=report["serverBefore"]
    after=report["serverAfter"]
    assert after["handles"]<=before["handles"]+1, (before,after)
    if limit:=os.getenv("MAX_SERVER_DELTA_MIB"):
        assert after["pssMiB"]-before["pssMiB"]<=float(limit),(before,after)
    if os.getenv("MAX_CONNECT_MS"):
        delay=median(s["connectMs"] for s in report["sessions"])
        assert delay<=float(os.environ["MAX_CONNECT_MS"]), f"Slow connection setup: {delay} ms"
    if os.getenv("MAX_STANDBY_MIB"):
        assert report["sessions"][-1]["host"]["pssMiB"] <= float(os.environ["MAX_STANDBY_MIB"]), "High standby memory"
    if limit:=os.getenv("MAX_IDLE_ANON_MIB"):
        for role in ("host","controller"):
            if role not in report["waiting"]:continue
            baseline=report["waiting"][role]["anonymousMiB"]
            growth=[round(s[role]["anonymousMiB"]-baseline,1) for s in report["sessions"]]
            print(role,"anonymous MiB above standby",growth)
            assert max(growth)<=float(limit),(role,growth)
    assert report["waiting"]["server"]["threads"] <= 8, "Too many idle broker threads"


def browser_sessions(work,url):
    def session(n):
        nonlocal page
        connect = page.get_by_role("button",name="连接",exact=True).first
        expect(connect).to_be_enabled(timeout=10000)
        started = time.monotonic()
        connect.click()
        pixel(page,0 if n else 2)
        first_ms = round(1000*(time.monotonic() - started),2)
        page.locator("video").click()
        pixel(page,1)
        page.keyboard.press("x")
        pixel(page,0)
        if n % 3 == 2:
            page.close()
            page = context.new_page()
            page.goto(url)
        else:
            page.get_by_role("button",name="断开",exact=True).click()
            expect(page.locator("#session")).to_be_hidden()
            assert page.locator("video").evaluate("v => !v.srcObject")
        return first_ms
    with sync_playwright() as pw:
        driver = pw.chromium.launch(executable_path="/usr/bin/chromium",headless=True)
        context = driver.new_context()
        page = context.new_page()
        code = enroll(page,url)
        with process(sys.executable,"tests/surface.py"), host(work,url,code) as endpoint:
            report=exercise(endpoint,session)
        driver.close()
        return report


def desktop_sessions(work,url):
    from browser import pair_host
    from Xlib import X
    from Xlib.display import Display
    from native import login, pixel, register, screenshot, xdo
    def first_picture(channel):
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            bgr = window.get_image(330,300,1,1,X.ZPixmap,0xffffffff).data[:3]
            if bgr[2-channel] > 150 and bgr[1] < 115 and bgr[channel] < 115:
                return
            time.sleep(.001)
        raise TimeoutError("Missing first picture")
    def session(n):
        started = time.monotonic()
        if "--relay" in sys.argv:
            xdo("mousemove","--sync","--window",wid,746,80,"click",1)
        else:
            xdo("key","Return")
        try:
            first_picture(0 if n else 2)
            first_ms = round(1000*(time.monotonic()-started),2)
            xdo("mousemove","--window",wid,400,326,"click",1)
            wait_for(lambda:pixel(1))
        except TimeoutError:
            screenshot("reconnect-failed")
            print("Host pointer",sp.check_output(["xdotool","getmouselocation"],env={**os.environ,"DISPLAY":":91"},text=True))
            print(log.read_text()[-650:])
            raise
        assert window.query_tree().children
        xdo("key","x")
        wait_for(lambda:pixel(0))
        xdo("key","ctrl+shift+F12")
        def devices_visible():
            if window.query_tree().children:
                return False
            bgr = window.get_image(400,350,1,1,X.ZPixmap,0xffffffff).data[:3]
            return (bgr[0] >= 225 and bgr[1] >= 225 and bgr[2] >= 225) or (bgr[2] < 60 and bgr[0] >= bgr[2])
        wait_for(devices_visible,1)
        return first_ms

    app=pair_host(work,url,register(url))
    size=os.getenv("HOST_SIZE","800x600")
    assert size in ("800x600","1920x1080","3840x2160")
    if size != "800x600":
        os.environ.setdefault("EXPECT_XSHM","pixmap")
    with process("Xvfb",":91","-screen","0",size+"x24","-nolisten","tcp"):
        wait_for(lambda:Path("/tmp/.X11-unix/X91").exists())
        env={"DISPLAY":":91"}
        # The saved device is offline at login. Start it just before pressing Enter,
        # before the next background poll can refresh the list.
        with process(sys.executable,"tests/surface.py",env=env), login(work,url,connect=False) as wid:
            xdo("windowsize","--sync",wid,800,626)
            display=Display()
            window=display.create_resource_object('window',int(wid))
            pid,=named("raydesk")
            log=work/"endpoint.log"
            with log.open("w") as out, process(*app,"run","--unattended","--inbox",work/"inbox",env=env,stderr=out) as endpoint:
                wait_for(lambda:"已上线" in log.read_text())
                report=exercise(endpoint,session,controller=pid)
            display.close()
            if size != "800x600":
                # The first surface should already fit the window's 800x600 canvas.
                sizes = [line.split()[-1] for line in (work/"viewer.log").read_text().splitlines()
                         if "First video surface" in line]
                assert sizes == ["800x450"]*len(report["sessions"]),sizes
            return report


with tempfile.TemporaryDirectory() as tmp:
    work = Path(tmp)
    os.environ.setdefault("XDG_RUNTIME_DIR",tmp)
    with network(work) as ice, server(work,ice) as url:
        pid,=named("raydesk-server")
        before=sample({"server":pid})["server"]
        report=desktop_sessions(work,url) if "--native" in sys.argv else browser_sessions(work,url)
        report["serverBefore"]=before
        report["serverAfter"]=sample({"server":pid})["server"]
        print("Server handles before and after all clients",before["handles"],report["serverAfter"]["handles"])
        verify(report)
