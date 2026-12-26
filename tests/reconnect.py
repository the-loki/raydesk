"""Exercise many real sessions against an enrolled, continuously running host."""
from pathlib import Path
import json
import os
import sys
import tempfile
import time

from browser import ART, enroll, expect, host, network, pixel, process, server, sync_playwright
from usage import Usage, named


def sample(pids):
    meters = {role: Usage([pid]) for role, pid in pids.items()}
    time.sleep(.35)
    result = {role: meter.report() for role,meter in meters.items()}
    for role, pid in pids.items():
        root = Path(f"/proc/{pid}")
        result[role]["handles"] = len(list((root/"fd").iterdir()))
        result[role]["threads"] = len(list((root/"task").iterdir()))
    return result


def exercise(context, page, url, endpoint):
    server_pid, = named("raydesk-server")
    pids = {"host":endpoint.pid, "server":server_pid}
    cycles = int(os.environ.get("CYCLES","12"))
    assert cycles >= 3
    report = {"waiting":sample(pids), "sessions":[]}
    print("Ready without an active controller", report["waiting"])
    for n in range(cycles):
        assert endpoint.poll() is None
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
        time.sleep(.6)
        info = sample(pids)
        print(n + 1, first_ms, "ms to first picture", info["host"])
        report["sessions"].append({"connectMs":first_ms,**info})
    target = ART / ("reconnect-relay.json" if "--relay" in sys.argv else "reconnect.json")
    target.write_text(json.dumps(report,indent=2)+"\n")
    for role in pids:
        baseline = report["sessions"][1][role]
        last = report["sessions"][-1][role]
        assert last["handles"] <= baseline["handles"] + 2, (role,baseline,last)
        assert last["threads"] <= baseline["threads"] + 4, (role,baseline,last)
    if os.getenv("MAX_STANDBY_MIB"):
        assert report["sessions"][-1]["host"]["pssMiB"] <= float(os.environ["MAX_STANDBY_MIB"]), "High standby memory"
    assert report["waiting"]["server"]["threads"] <= 8, "Too many idle broker threads"


with tempfile.TemporaryDirectory() as tmp, sync_playwright() as pw:
    work = Path(tmp)
    with network(work) as ice, server(work,ice) as url:
        driver = pw.chromium.launch(executable_path="/usr/bin/chromium",headless=True)
        context = driver.new_context()
        page = context.new_page()
        code = enroll(page,url)
        with process(sys.executable,"tests/surface.py"), host(work,url,code) as endpoint:
            exercise(context,page,url,endpoint)
        driver.close()
