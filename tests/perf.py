"""Measure the whole session. All displays and files live in the container."""
from browser import ART, BIN, host, network, process, server, wait_for, expect, sync_playwright
from native import register
from pathlib import Path
from contextlib import nullcontext
import json
import os
import sys
import tempfile
import time
import subprocess as sp

COUNT=int(os.getenv("SAMPLES","100"))
def summary(values):
    if not values:return {}
    ordered=sorted(values)
    return {f"p{p}":round(ordered[min(len(ordered)-1,int((len(ordered)-1)*p/100+.5))],2)
            for p in (50,90,95,99,100)}

def rss(pid):
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            if line.startswith("VmRSS:"):return round(int(line.split()[1])/1024,1)

def browser(url):
    headed="--headed" in sys.argv
    env=dict(os.environ)
    if headed: env["DISPLAY"]=":92"
    server=process("Xvfb",":92","-screen","0","1920x1270x24","-nolisten","tcp") if headed else nullcontext()
    with server, sync_playwright() as pw:
        if headed:wait_for(lambda:Path("/tmp/.X11-unix/X92").exists())
        driver=pw.chromium.launch(executable_path="/usr/bin/chromium",headless=not headed,env=env,
            args=["--window-position=0,0","--window-size=1920,1270","--disable-background-timer-throttling","--disable-renderer-backgrounding"])
        page=driver.new_page(viewport={"width":1920,"height":1140})
        page.add_init_script("""window.RTCPeerConnection = class extends RTCPeerConnection {
            constructor(options) {super(options); window.measured=this}
        }""")
        page.goto(url)
        page.get_by_label("用户名",exact=True).fill("alice")
        page.get_by_label("密码",exact=True).fill("test-passphrase-long")
        page.get_by_role("button",name="登录",exact=True).click()
        page.get_by_role("button",name="连接",exact=True).first.click(timeout=15000)
        route="中继" if "--relay" in sys.argv else "直连"
        expect(page.locator("#route")).to_contain_text(route,timeout=15000)
        page.wait_for_function("document.querySelector('video').videoWidth === 1920")
        page.wait_for_timeout(2000)
        if headed:
            page.locator("video").focus()
            wid=sp.check_output(["xdotool","search","--onlyvisible","--class","chromium"],env=env).decode().splitlines()[-1]
            sp.run(["xdotool","windowfocus",wid],env=env,check=True)
            data=observe("chromium")
        else:
            data=page.evaluate(Path("tests/perf/browser.js").read_text(),COUNT)
        page.screenshot(path=ART/"motion.png")
        driver.close()
        return data

def native(url,work):
    env={**os.environ,"DISPLAY":":92","XDG_RUNTIME_DIR":str(work),"RAYDESK_SERVER":url,"HOME":str(work),"RAYDESK_RENDER_LOG":"1"}
    if "--vulkan" not in sys.argv:
        env["VK_ICD_FILENAMES"]="/dev/null"
    with process("Xvfb",":92","-screen","0","1920x1138x24","-nolisten","tcp"):
        wait_for(lambda:Path("/tmp/.X11-unix/X92").exists())
        with process(BIN/"raydesk",env=env) as controller:
            def xdo(*args):
                return sp.run(["xdotool",*map(str,args)],env=env,text=True,stdout=sp.PIPE,stderr=sp.DEVNULL).stdout.strip()
            def window():
                assert controller.poll() is None
                return xdo("search","--onlyvisible","--name","Raydesk")
            wid=wait_for(window,15)
            xdo("windowmove",wid,0,0,"windowsize",wid,1920,1138,"windowfocus",wid)
            time.sleep(.5)
            xdo("type","alice")
            xdo("key","Tab")
            xdo("type","test-passphrase-long")
            xdo("key","Return")
            time.sleep(.8)
            xdo("key","Return")
            return observe("native",controller.pid)


def observe(name,pid=None):
    from Xlib import X, XK, display
    from Xlib.ext import xtest
    from PIL import ImageGrab
    d=display.Display(":92")
    root=d.screen().root
    key=d.keysym_to_keycode(XK.string_to_keysym("x"))
    # Read a single scanline on the controller display, independent of the decoder.
    line=110 if pid else 223
    def sample():
        data=root.get_image(0,line,768,1,X.ZPixmap,0xffffffff).data
        marker=data[52*4:52*4+3]
        stamp=sum((data[(216+i*48)*4+1]>130)<<i for i in range(12))
        return marker,stamp
    try:
        wait_for(lambda:sample()[0][2]>190 and sample()[0][1]<75,10)
        time.sleep(2.5)
        marker,stamp=sample()
        state=marker[1]>marker[2]
        last=time.monotonic()
        start=last
        delays=[]
        intervals=[]
        sent=None
        next_press=start+.1
        while len(delays)<COUNT:
            now=time.monotonic()
            if sent is None and now>next_press:
                sent=now
                xtest.fake_input(d,X.KeyPress,key)
                xtest.fake_input(d,X.KeyRelease,key)
                d.flush()
            marker,new_stamp=sample()
            now=time.monotonic()
            if stamp!=new_stamp:
                intervals.append(1000*(now-last))
                stamp=new_stamp
                last=now
            if sent and state!=(marker[1]>marker[2]):
                state=not state
                delays.append(1000*(now-sent))
                sent=None
                next_press=now+(.055+((len(delays)*31)%71)/1000)
            if sent and now-sent>3:raise RuntimeError("native marker timeout")
            time.sleep(.0005)
        elapsed=now-start
        return {"width":1920,"height":1080,"route":"relay" if "--relay" in sys.argv else "direct",
            "elapsed":elapsed,"distinctFps":len(intervals)/elapsed,"intervals":intervals,"rt":delays,
            "controllerRSS_MiB":rss(pid) if pid else None}
    finally:
        ImageGrab.grab(xdisplay=":92").save(ART/f"{name}-motion.png")
        d.close()


def main():
    mode="relay" if "--relay" in sys.argv else "direct"
    engine="gpu" if "--cpu" not in sys.argv else "cpu"
    viewer="native" if "--native" in sys.argv else "browser"
    display="window" if "--headed" in sys.argv else "vulkan" if "--vulkan" in sys.argv else viewer
    netem={key:os.environ[key] for key in ("DELAY","RATE","LOSS") if key in os.environ}
    base=ART/(f"{display}-{engine}-{mode}" + ("-netem" if netem else ""))
    with tempfile.TemporaryDirectory() as temp:
        work=Path(temp)
        with network(work) as net,server(work,net) as url:
            code=register(url)
            with process("target/qa/motion"),host(work,url,code,["--mbps","30"]+(["--cpu"] if engine=="cpu" else [])) as endpoint:
                data=native(url,work) if viewer=="native" else browser(url)
                data["hostRSS_MiB"]=rss(endpoint.pid)
                data["samples"]=COUNT
                data["netem"]=netem
                base.with_suffix(".json").write_text(json.dumps(data,indent=2))
                report={k:summary(v) if isinstance(v,list) else round(v,2) if isinstance(v,float) else v for k,v in data.items()}
                print(json.dumps(report,ensure_ascii=False,indent=2))
                base.with_suffix(".summary.json").write_text(json.dumps(report,ensure_ascii=False,indent=2)+"\n")
                assert (data["width"],data["height"])==(1920,1080)
                assert len(data["rt"])==COUNT
                if os.getenv("MIN_FPS"):
                    assert data["distinctFps"] >= float(os.environ["MIN_FPS"]), "Too few distinct frames"
                if os.getenv("MAX_P95_MS"):
                    assert report["rt"]["p95"] <= float(os.environ["MAX_P95_MS"]), "Response too slow"

if __name__=="__main__":
    main()
