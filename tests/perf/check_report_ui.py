"""Check the standalone report, including a phone viewport and non-window measurements."""
from pathlib import Path
import json
import subprocess
import sys
import tempfile

from playwright.sync_api import expect, sync_playwright


with tempfile.TemporaryDirectory() as directory, sync_playwright() as pw:
    root = Path(directory)
    row = dict(runs=2, samples=20, cpuSet=[4,5,6,7], targetFps=60, targetMbps=30, sourceHz=120, width=1920, height=1080,
               desktop="x11", controller="gpui-x11", workload="motion", encoder="NVENC", netem={},
               route="direct", ssimY={"p50":.97}, visibleFps=[59.8,60.1], fps=[54.5,58.2],
               rt={"p50":6.5,"p95":12.25,"p99":17.1,"p100":27.01})
    data = {
        "nvenc/native":{**row,"decoder":"NVDEC","loadByRun":[
            dict(containerCores=1.13,otherCores=.32,pressurePct=3.4,fps=58.2,p95=8.6),
            dict(containerCores=1.17,otherCores=2.10,pressurePct=11.35,fps=54.5,p95=19.47)]},
        "relay/chromium":{**row,"route":"中继","controller":"chromium-window",
                          "rt":{**row["rt"],"p95":29.6}},
        "pointer/native":{**row,"workload":"pointer"},
        "repaint/native":{**row,"workload":"repaint","udpReceiveDrops":0,"inputsWithDrops":0},
        "gnome-auto/native120hz":{**row,"desktop":"gnome","targetMbps":15},
        "kde-auto/native":{**row,"desktop":"kde","targetMbps":15,"encoder":"VA-API"},
        "presets/native60":{**row,"targetMbps":15},
        "presets/chromium60":{**row,"controller":"chromium-window","targetMbps":15},
        "refresh/xorg120":{**row,"controller":"chromium-window","browserDisplay":"Xorg 120 Hz",
            "targetFps":120,"animationHz":[119.5,120.1],"receivedFps":[116,117],"decodeFps":[112,113]},
        "data-outage/native-upload":{**row,"netem":{"outage":"data-1200ms"},
            "outageMs":[1202,1207],"interruptedMs":[200,230],"pausedInputs":[4,5],"pausedMaxMs":[245,257],
            "pausedToAppMs":[180,220],"pausedToViewerMs":[36,65]},
        "firefox/callback":{**row,"controller":"firefox-callback","encoder":"libvpx",
                            "decodeFps":[57,59],"fps":None,"visibleFps":None},
        "idle/native":{**row,"rt":None,"fps":None,"visibleFps":None,"workload":"idle",
                       "idleMbps":[.045,.05],"encoder":"</script><img src=bad>"},
    }
    source,report=root/"combined.json",root/"report.html"
    source.write_text(json.dumps(data))
    subprocess.run([sys.executable,"tests/report.py",source,report],check=True)
    with pw.chromium.launch(executable_path="/usr/bin/chromium") as browser:
        for w,h in [(1380,880),(360,780)]:
            page=browser.new_page(viewport={"width":w,"height":h},offline=True)
            errors=[]
            page.on("pageerror",lambda e:errors.append(str(e)))
            page.on("request",lambda req:errors.append(req.url) if req.url.startswith("http") else None)
            page.goto(report.as_uri())
            entries=page.locator("#rows button")
            expect(entries).to_have_count(12)
            expect(entries.first).to_have_attribute("aria-pressed", "true")
            expect(entries.first).to_contain_text("presets/native60", timeout=1000)
            expect(entries.first).to_contain_text("默认 60 FPS")
            expect(page.locator("#detail")).to_contain_text("15 Mbit/s")
            page.get_by_label("主控端").select_option("gpui")
            expect(entries).to_have_count(8)
            expect(entries.filter(has_text="gnome-auto/native120hz")).to_contain_text("GNOME 被控 · 默认档 · 120 Hz",timeout=1000)
            expect(entries.filter(has_text="kde-auto/native")).to_contain_text("Plasma 被控 · 默认档",timeout=1000)
            entries.filter(has_text="repaint/native").click()
            expect(page.locator("#detail")).to_contain_text("0 个包，涉及 0 次输入", timeout=1000)
            entries.filter(has_text="data-outage/native-upload").click()
            expect(page.locator("#detail")).to_contain_text("数据通道中断")
            expect(page.locator("#detail")).to_contain_text("245–257 ms")
            expect(page.locator("#detail")).to_contain_text("180–220 ms",timeout=1000)
            expect(page.locator("#detail")).to_contain_text("36–65 ms",timeout=1000)
            expect(page.locator("#detail")).not_to_contain_text("模拟断网")
            entries.filter(has_text="pointer/native").click()
            expect(page.locator("#detail")).to_contain_text("鼠标移动到窗口像素变化",timeout=1000)
            entries.filter(has_text="nvenc/native").click()
            expect(page.locator("#detail")).to_contain_text("12.25")
            expect(page.locator("#detail")).to_contain_text("54.5")
            expect(page.locator("#detail")).to_contain_text("4 个逻辑 CPU")
            expect(page.locator("#detail")).to_contain_text("NVDEC",timeout=1000)
            page.get_by_label("按场景搜索").fill("nvdec")
            expect(entries).to_have_count(1)
            page.get_by_label("按场景搜索").fill("")
            rows=page.locator("#detail tbody tr")
            expect(rows).to_have_count(2,timeout=1000)
            expect(rows.nth(0)).to_contain_text("0.32")
            expect(rows.nth(1)).to_contain_text("11.35")
            expect(rows.nth(1)).to_contain_text("19.47")
            assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
            page.get_by_label("主控端").select_option("chromium")
            expect(entries).to_have_count(3)
            expect(entries.first).to_contain_text("presets/chromium60")
            expect(entries.first).to_contain_text("默认 60 FPS")
            entries.filter(has_text="relay/chromium").click()
            expect(page.locator("#detail")).to_contain_text("29.6")
            page.get_by_label("按场景搜索").fill("Xorg")
            expect(entries).to_have_count(1)
            expect(entries.first).to_contain_text("Xorg 120 Hz")
            expect(entries.first).to_contain_text("120 FPS")
            expect(page.locator("#detail")).to_contain_text("Xorg 120 Hz")
            expect(page.locator("#detail")).to_contain_text("119.5–120.1 Hz")
            expect(page.locator("#detail")).to_contain_text("116–117 FPS")
            expect(page.locator("#detail")).to_contain_text("112–113 FPS")
            page.get_by_label("按场景搜索").fill("no-match")
            expect(entries).to_have_count(0)
            expect(page.locator("#detail")).not_to_contain_text("29.6")
            page.get_by_role("button",name="重置筛选").click()
            entries.filter(has_text="firefox/callback").click()
            expect(page.locator("#detail")).to_contain_text("回调")
            entries.filter(has_text="idle/native").click()
            expect(page.locator("#detail")).to_contain_text("0.045")
            assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
            assert page.locator("img[src='bad']").count()==0 and not errors, errors
            page.close()
print("Offline report passed on desktop and phone layouts.")
