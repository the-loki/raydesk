"""Measure the whole session. All displays and files live in the container."""
from browser import ART, BIN, host, network, process, server, wait_for, expect, sync_playwright
from native import register
from usage import CpuLoad, Usage, named, udp_receive_drops
from results import summary, capture_rates, decoder_rates
from pathlib import Path
from contextlib import closing, nullcontext, contextmanager
from fractions import Fraction
import json
import os
import re
import sys
import tempfile
import time
import subprocess as sp

COUNT=int(os.getenv("SAMPLES","100"))
DEFAULT_HZ=240 if int(os.getenv("FPS","60"))>60 else 120
SOURCE_HZ=int(os.getenv("SOURCE_HZ",DEFAULT_HZ))
assert SOURCE_HZ in (60,120,240)
IDLE="--idle" in sys.argv
REPAINT="--repaint" in sys.argv
POINTER="--pointer" in sys.argv
SCALED="--scaled" in sys.argv
WINDOW="--window" in sys.argv
STAGES="--stages" in sys.argv
FIREFOX="--firefox" in sys.argv
SWAY="--sway" in sys.argv
SWAY_VIEWER="--sway-viewer" in sys.argv
PANELS="--panels" in sys.argv
SETTLE="--settle" in sys.argv
OUTAGE="--outage" in sys.argv
DATA_OUTAGE="--data-outage" in sys.argv
PORTAL=os.getenv("PORTAL_SOURCE")
WAYLAND=bool(PORTAL) or SWAY
DESKTOP=os.environ["PORTAL_TEST_DESKTOP"].lower() if PORTAL else "sway" if SWAY else "x11"
SIZE=os.getenv("VIDEO_SIZE","1920x1080")
WIDTH,HEIGHT=map(int,SIZE.split("x"))

def rss(pid):
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            if line.startswith("VmRSS:"):return round(int(line.split()[1])/1024,1)


def interrupt_link():
    gate=Path(os.environ["OUTAGE_GATE"])
    with (gate/"start").open("w") as trigger:
        trigger.write("go\n")
    deadline=time.monotonic()+2
    while not (gate/"down").exists():
        if time.monotonic()>deadline:raise TimeoutError("Outage did not begin")
        time.sleep(.001)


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
        page.get_by_role("button",name="文件",exact=True).click()
        page.locator("#reload-files").wait_for()
        if self.download:
            button=page.get_by_role("button",name="下载 payload.dat")
            expect(button).to_be_enabled()
            self.started=time.time()
            button.click()
        else:
            self.started=time.time()
            page.locator("#upload").set_input_files(self.source)
        page.get_by_role("button",name="关闭工具面板").click()
        page.locator("video").focus()

    def desktop(self,xdo,env):
        if self.download:
            xdo("mousemove",WIDTH-178,28,"click",1)
            time.sleep(.5)
            self.started=time.time()
            xdo("mousemove",WIDTH-47,305,"mousedown",1,"mouseup",1)
            xdo("mousemove",WIDTH-178,28,"mousedown",1,"mouseup",1)
        else:
            sp.run(["xclip","-selection","clipboard","-in","-target","text/uri-list"],
                input=(self.source.as_uri()+"\r\n").encode(),env=env,stdout=sp.DEVNULL,stderr=sp.DEVNULL,check=True)
            self.started=time.time()
            xdo("key","ctrl+v")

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


def media_counters(page):
    return page.evaluate("""async () => {
        const all = await window.measured.getStats()
        const video = [...all.values()].find(s=>s.type==='inbound-rtp' && s.kind==='video')
        return [video.timestamp, video.framesReceived, video.framesDecoded]
    }""")


@contextmanager
def viewer_screen(env,extra):
    high="--xorg120" in sys.argv
    if high:
        assert SIZE=="1920x1080"
        server=process("/usr/lib/xorg/Xorg",":92","-config","virtual-120.conf","-noreset","-nolisten","tcp",
                       env={"XDG_DATA_HOME":"/tmp/virtual-xorg"})
    else:
        server=process("Xvfb",":92","-screen","0",f"{WIDTH}x{HEIGHT+extra}x24","-nolisten","tcp")
    with server:
        wait_for(lambda:Path("/tmp/.X11-unix/X92").exists())
        if high:
            modes=sp.check_output(["xrandr","--current"],env=env,text=True)
            assert re.search(r"1920x1270.*\b120\.00\*",modes), "Expected active 120 Hz Xorg mode"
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
def controller_desktop(work,env):
    if not SWAY_VIEWER:
        yield env
        return
    config=work/"sway.conf"
    config.write_text(f"""xwayland disable
default_border none
output * mode {WIDTH}x{HEIGHT+58}
seat seat0 hide_cursor 0
focus_follows_mouse no
""")
    with process("sway","--unsupported-gpu","-c",str(config),env={
            **env,"WLR_BACKENDS":"x11","WLR_RENDERER":"pixman","WLR_LIBINPUT_NO_DEVICES":"1"}) as compositor:
        def socket():
            assert compositor.poll() is None
            return next((s.name for s in work.glob("wayland-*") if s.is_socket()),None)
        yield {**env,"DISPLAY":"","WAYLAND_DISPLAY":wait_for(socket),
               "XDG_SESSION_TYPE":"wayland","XDG_CURRENT_DESKTOP":"sway"}


def native(url,work,transfer):
    env={**os.environ,"DISPLAY":":92","XDG_RUNTIME_DIR":str(work),"RAYDESK_SERVER":url,"HOME":str(work),"RAYDESK_RENDER_LOG":"1"}
    if "--vulkan" not in sys.argv and not SWAY_VIEWER:
        env["VK_ICD_FILENAMES"]="/dev/null"
    with viewer_screen(env,58) as screen:
        log=work/"viewer.log"
        with controller_desktop(work,env) as desktop,log.open("w") as stream,process(BIN/"raydesk",env=desktop,stderr=stream) as controller:
            def xdo(*args):
                return sp.run(["xdotool",*map(str,args)],env=env,text=True,stdout=sp.PIPE,stderr=sp.DEVNULL).stdout.strip()
            def window():
                assert controller.poll() is None
                if SWAY_VIEWER:
                    from Xlib.display import Display
                    with closing(Display(":92")) as d:
                        return next((w.id for w in d.screen().root.query_tree().children
                                     if w.get_geometry().width==WIDTH),None)
                return xdo("search","--onlyvisible","--name","Raydesk")
            wid=wait_for(window,15)
            xdo("windowmove",wid,0,0,"windowsize",wid,WIDTH,HEIGHT+58,"windowfocus",wid)
            time.sleep(1.4 if SWAY_VIEWER else .5)
            if SWAY_VIEWER:
                socket,=work.glob("sway-ipc.*.sock")
                output,=json.loads(sp.check_output(["swaymsg","-s",socket,"-r","-t","get_outputs"],env=env))
                mode=output["current_mode"]
                assert (mode["width"],mode["height"])==(WIDTH,HEIGHT+58)
            xdo("type","alice")
            xdo("key","Tab")
            xdo("type","test-passphrase-long")
            xdo("key","Return")
            # Wait for the actual enabled Connect button, including under delayed signaling.
            from Xlib import X, display
            d=display.Display(":92")
            def can_connect():
                p=d.screen().root.get_image(WIDTH-105,178,1,1,X.ZPixmap,0xffffffff).data
                return p[0]>190 and p[1]<125 and p[2]<80
            try:
                wait_for(can_connect,15)
            except TimeoutError:
                from PIL import ImageGrab
                ImageGrab.grab(xdisplay=":92").save(ART/"controller-login-failed.png")
                raise
            finally:
                d.close()
            if SCALED:xdo("windowsize","--sync",wid,WIDTH//2,HEIGHT//2+110)
            if WINDOW:xdo("windowsize","--sync",wid,1040,712)
            xdo("key","Return")
            if PORTAL:
                from portal_dialog import choose
                choose(True)
            slow="--slow-display" in sys.argv
            with process(sys.executable, "tests/perf/slow_display.py",env=env) if slow else nullcontext():
                data=observe("native",controller.pid,lambda:transfer.desktop(xdo,env) if transfer else None)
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


def reference_image():
    from PIL import Image, ImageGrab
    if PORTAL:
        return Image.frombytes("RGB",(WIDTH,HEIGHT),Path(os.environ["WALLPAPER"]).read_bytes(),"raw","BGRX")
    return ImageGrab.grab(xdisplay=os.environ["DISPLAY"])


def transmitted_bytes():
    return sum(int(f.read_text()) for f in Path("/sys/class/net").glob("*/statistics/tx_bytes"))


def idle_quality(top):
    from PIL import ImageGrab
    from quality import score, tick
    times=[.25,.75,1.5,2.5,3.5,6.5,8.5]
    if "--long" in sys.argv:
        times.extend([30,32.5,36,41])
    traffic=[]
    usage=None
    def pictures():
        nonlocal usage
        start=time.monotonic()
        source=reference_image()
        for at in times:
            time.sleep(max(0,start+at-time.monotonic()))
            if at==3.5:measurements=start_usage()
            if at==times[-1]:usage=finish_usage(measurements)
            traffic.append(transmitted_bytes())
            yield ImageGrab.grab(xdisplay=":92"),source
    scores=score(pictures(),top,480//SOURCE_HZ,from_origin=bool(PORTAL))
    sp.run(["xdotool","key","x"],env={**os.environ,"DISPLAY":":92"},check=True)
    time.sleep(1.5)
    source=reference_image()
    screen=ImageGrab.grab(xdisplay=":92")
    assert (PORTAL or tick(source,0)==137) and tick(screen,top)==137, "The settled view did not change"
    settled=score([(screen,source)],top,480//SOURCE_HZ,from_origin=bool(PORTAL))[0]
    return {"width":WIDTH,"height":HEIGHT,"usage":usage,"ssimY":scores,"qualityAt":dict(zip(times,scores)),"settledY":settled,
            "idleMbps":(traffic[-1]-traffic[4])*8e-6/(times[-1]-times[4])}


def start_usage():
    return {"system":CpuLoad(), "host":Usage(named("raydesk-host")),
            "controller":Usage(named("raydesk" if "--native" in sys.argv else "firefox" if FIREFOX else "chromium"))}


def finish_usage(usage):
    return {role:measurement.report() for role,measurement in usage.items()}


def observe(name,pid=None,begin=None,measured_page=None):
    from Xlib import X, XK, display
    from Xlib.ext import xtest
    from PIL import ImageGrab
    d=display.Display(":92")
    remote=display.Display() if STAGES and not WAYLAND else None
    root=d.screen().root
    key=d.keysym_to_keycode(XK.string_to_keysym("x"))
    # Read a single scanline on the controller display, independent of the decoder.
    divisor=Fraction(WIDTH,1040) if WINDOW else 2 if SCALED else 1
    def browser_top():
        # Browser chrome varies by engine. Find the 144-pixel red marker on screen.
        data=root.get_image(32,0,1,500,X.ZPixmap,0xffffffff).data
        run=0
        for y in range(500):
            run=run+1 if data[y*4+2]>180 and data[y*4+1]<75 else 0
            if run==128:return y-run+1
    top=93 if WINDOW else 84 if SCALED else 58 if pid else wait_for(browser_top)
    line=top+52//divisor
    pos=52//divisor*4
    stamp_offsets=[(216+i*48)//divisor*4+1 for i in range(12)]
    press_offsets=[(72+i*16)//divisor*4+1 for i in range(8)]
    def sample():
        data=root.get_image(0,line,768,1,X.ZPixmap,0xffffffff).data
        marker=data[pos:pos+3]
        stamp=sum((data[offset]>130)<<i for i,offset in enumerate(stamp_offsets))
        press=sum((data[offset]>130)<<i for i,offset in enumerate(press_offsets))
        return marker,stamp,press
    try:
        wait_for(lambda:sample()[0][2]>190 and sample()[0][1]<75,10)
        if IDLE:return idle_quality(top)
        time.sleep(2.5)
        if begin:begin()
        wait_for(lambda:sample()[0][2]>190 and sample()[0][1]<75,5)
        marker,stamp,press=sample()
        assert press == 0 and marker[2] > 190
        if measured_page:before=media_counters(measured_page)
        usage=start_usage()
        initial_bytes=transmitted_bytes()
        last=time.monotonic()
        start=last
        delays=[]
        intervals=[]
        input_only=0
        sent_at=[]
        presses=[]
        arrived=[]
        inputs=[]
        returns=[]
        sent=None
        drops=[]
        next_press=start+.1
        while len(delays)<COUNT:
            now=time.monotonic()
            if sent is None and now>next_press:
                if (OUTAGE or DATA_OUTAGE) and len(delays)==COUNT//2:
                    interrupt_link()
                    now=time.monotonic()
                if REPAINT:
                    before_drops=udp_receive_drops()
                    now=time.monotonic()
                sent=now
                sent_at.append(time.time())
                if STAGES:presses.append(sent)
                if POINTER:
                    goal=(len(delays)+1)&255
                    xtest.fake_input(d,X.MotionNotify,x=256+((goal*73)&255)*5,y=top+420+200*(goal%2))
                else:
                    xtest.fake_input(d,X.KeyPress,key)
                    xtest.fake_input(d,X.KeyRelease,key)
                d.flush()
            expected=(len(delays)+1)&255
            if remote and sent and len(arrived)==len(delays):
                pixels=remote.screen().root.get_image(0,52,192,1,X.ZPixmap,0xffffffff).data
                if sum((pixels[(72+i*16)*4+1]>130)<<i for i in range(8))==expected:
                    arrived.append(time.monotonic())
            previous_press=press
            marker,new_stamp,press=sample()
            now=time.monotonic()
            animated=stamp!=new_stamp
            if animated:
                intervals.append(1000*(now-last))
                stamp=new_stamp
                last=now
            correct_color=(marker[1]>180 and marker[2]<75) if expected&1 else (marker[2]>180 and marker[1]<75)
            if sent and press==expected and correct_color:
                # A key can repaint its patch between two animation ticks.
                if not animated and previous_press!=press:
                    input_only+=1
                delays.append(1000*(now-sent))
                if REPAINT:
                    drops.append(udp_receive_drops()-before_drops)
                if remote:
                    assert len(arrived)==len(delays)
                    inputs.append(1000*(arrived[-1]-sent))
                    returns.append(1000*(now-arrived[-1]))
                sent=None
                next_press=now+(1.9 if REPAINT else .055)+((len(delays)*31)%71)/1000
            if sent and now-sent>3:raise RuntimeError(f"marker timeout: expected {expected} got {press}, no frame change for {now-last:.2f} s")
            time.sleep(.0005)
        elapsed=now-start
        wire=(transmitted_bytes()-initial_bytes)*8e-6/elapsed
        usage=finish_usage(usage)
        video={"udpReceiveDrops":drops} if REPAINT else {}
        if measured_page:
            timestamp,received,decoded=media_counters(measured_page)
            span=(timestamp-before[0])/1000
            assert span>0 and received>before[1] and decoded>before[2]
            video.update(receivedFps=(received-before[1])/span,decodeFps=(decoded-before[2])/span)
        memory=rss(pid) if pid else None
        from quality import score
        reference=reference_image() if PORTAL else None
        def pictures():
            for _ in range(8):
                yield ImageGrab.grab(xdisplay=":92"), reference if PORTAL else reference_image()
                time.sleep(.075)
        quality=score(pictures(),top,480//SOURCE_HZ,divisor,from_origin=bool(PORTAL),panels=PANELS)
        settled={}
        if SETTLE:
            from quality import tick
            sp.run(["xdotool","key","s"],env={**os.environ,"DISPLAY":":92"},check=True)
            target=((COUNT&255)*137)&4095
            wait_for(lambda:tick(reference_image(),0)==target,3)
            wait_for(lambda:tick(ImageGrab.grab(xdisplay=":92"),top,divisor)==target,3)
            frozen=reference_image()
            times=[.25,1,2,3,4,6]
            def after_stop():
                stop=time.monotonic()
                for offset in times:
                    time.sleep(max(0,stop+offset-time.monotonic()))
                    screen=ImageGrab.grab(xdisplay=":92")
                    assert tick(screen,top,divisor)==target
                    yield screen,frozen
            scores=score(after_stop(),top,480//SOURCE_HZ,divisor,panels=True)
            settled["qualityAt"]=dict(zip(times,scores))
            settled["settledY"]=settled["qualityAt"][4]
        return {"sentAt":sent_at,"ssimY":quality,"width":WIDTH,"height":HEIGHT,"route":"relay" if "--relay" in sys.argv else "direct",
            "usage":usage,"pressed":presses,**({"toHost":inputs,"toViewer":returns} if remote else {}),
            "startedAt":start,"presentedWidth":WIDTH//divisor,"presentedHeight":HEIGHT//divisor,
            "elapsed":elapsed,"distinctFps":len(intervals)/elapsed,"intervals":intervals,"rt":delays,
            "visibleFps":(len(intervals)+input_only)/elapsed,"inputOnlyFrames":input_only,
            "controllerRSS_MiB":memory,"wireMbps":wire,**video,**settled}
    finally:
        ImageGrab.grab(xdisplay=":92").save(ART/f"{name}-motion.png")
        if remote:remote.close()
        d.close()


def main():
    mode="relay" if "--relay" in sys.argv else "direct"
    engine="gpu" if "--cpu" not in sys.argv else "cpu"
    viewer="native" if "--native" in sys.argv else "browser"
    display="window" if "--headed" in sys.argv else "vulkan" if "--vulkan" in sys.argv else viewer
    if SWAY_VIEWER:
        assert viewer=="native" and not (SCALED or WINDOW)
        display="gpui-sway"
    if FIREFOX:
        assert viewer=="browser" and engine=="cpu", "Use --firefox --cpu for the VP8 test"
        display="firefox-window" if "--headed" in sys.argv else "firefox"
    netem={key:os.environ[key] for key in ("DELAY","RATE","LOSS") if key in os.environ}
    fps=int(os.getenv("FPS","60"))
    mbps=int(os.getenv("MBPS","30"))
    assert 1 <= fps <= 120 and 1 <= mbps <= 100
    flags=["--fps", str(fps), "--mbps", str(mbps)]
    if engine == "cpu":
        flags.append("--cpu")
    with tempfile.TemporaryDirectory() as temp:
        work=Path(temp)
        transfer=BackgroundFile(work) if "--download" in sys.argv or "--upload" in sys.argv else None
        if DATA_OUTAGE:assert viewer=="native" and not OUTAGE
        if SETTLE:assert PANELS and not transfer
        if transfer or IDLE or STAGES or REPAINT or SETTLE:
            assert viewer=="native" or "--headed" in sys.argv
        assert not ((IDLE and (transfer or STAGES or REPAINT)) or (REPAINT and transfer))
        if SCALED or WINDOW:assert viewer=="native" and not (transfer or IDLE)
        assert not (SCALED and WINDOW)
        with network(work) as net,server(work,net) as url:
            code=register(url)
            scene = {"SOURCE_HZ":str(SOURCE_HZ)}
            if POINTER:
                assert viewer=="native" or "--headed" in sys.argv
                assert not (WAYLAND or SWAY_VIEWER or SCALED or WINDOW or transfer or IDLE or REPAINT or PANELS)
                scene["POINTER_MARKER"]="1"
            if PANELS:
                assert not (WAYLAND or IDLE or REPAINT)
                scene["PANELS"]="1"
            if IDLE or REPAINT:scene["STILL_DESKTOP"]="1"
            if STAGES: scene.update(KEY_LOG=str(work/"presses"),MOTION_LOG=str(work/"frames"))
            if "--slow-source" in sys.argv: scene["SLOW_SOURCE"]="1"
            app=["target/qa/motion"]
            desktop={}
            if WAYLAND:
                assert "--slow-source" not in sys.argv
                desktop={"WAYLAND_DISPLAY":PORTAL or os.environ["SWAY_SOURCE"],"XDG_SESSION_TYPE":"wayland",
                         "XDG_CURRENT_DESKTOP":os.getenv("PORTAL_TEST_DESKTOP","sway"),"DISPLAY":""}
                if PORTAL:
                    desktop["RAYDESK_CAPTURE"]="portal"
                scene.update(desktop,GDK_BACKEND="wayland")
                if STAGES:scene["DRAW_LOG"]=str(work/"draws")
                app=[sys.executable,"tests/perf/wayland_motion.py"]
            with process(*app,env=scene), (work/"host.log").open("w") as log, host(work,url,code,flags,log,env=desktop) as endpoint:
                try:
                    if DESKTOP=="gnome":
                        from portal_dialog import xdo
                        time.sleep(1)
                        xdo("mousemove",WIDTH//2,HEIGHT//2,"key","Escape")
                        time.sleep(.6)
                    data=native(url,work,transfer) if viewer=="native" else browser(url,transfer)
                    sent_at=data.pop("sentAt",None)
                    start=data.pop("startedAt",None)
                    pressed=data.pop("pressed",None)
                    if STAGES:
                        frames = [float(t) for t in (work/"frames").read_text().splitlines()]
                        visible = [t for t in frames if start < t <= start+data["elapsed"]]
                        data["sourceFps"] = len(visible)/data["elapsed"]
                        data["sourceIntervals"] = [(b-a)*1000 for a,b in zip(visible,visible[1:])]
                        times = [float(t) for t in (work/"presses").read_text().splitlines()]
                        assert len(times) == COUNT, "Source application received an unexpected press count"
                        data["toApp"] = [(b-a)*1000 for a,b in zip(pressed,times)]
                        if WAYLAND:
                            # The outer X11 window and the Wayland capture can present in either order.
                            draws=[float(t) for t in (work/"draws").read_text().splitlines()]
                            assert len(draws)==COUNT
                            data["toHost"]=[(b-a)*1000 for a,b in zip(pressed,draws)]
                            data["toViewer"]=[rt-sent for rt,sent in zip(data["rt"],data["toHost"])]
                            assert min(data["toViewer"])>=0
                        data["redraw"] = [a-b for a,b in zip(data["toHost"],data["toApp"])]
                        assert min(data["toApp"]) >= 0 and min(data["redraw"]) >= 0
                finally:
                    trace=(work/"host.log").read_text()
                    print(trace)
                    if endpoint.poll() is not None:
                        print("Host exited unexpectedly",endpoint.returncode)
                backend=re.search(rf"(?:H\.264|VP8) (\S+) {SIZE} (\d+)fps",trace)
                assert backend and int(backend[2]) == fps
                if SWAY:assert "wlroots" in trace, "Expected a native Wayland capture"
                if PORTAL:assert "Wayland · 已授权" in trace, "Expected an authorized portal capture"
                data.update(capture_rates(trace))
                formats=re.findall(r"(?:H\.264|VP8) (\S+) (\d+x\d+) (\d+)fps",trace)
                assert all(codec==backend[1] and int(limit)==fps for codec,size,limit in formats)
                data["videoSizes"]=[size for codec,size,limit in formats]
                if engine == "cpu":
                    assert backend[1]==("libvpx" if FIREFOX else "OpenH264" if "--openh264" in sys.argv else "x264")
                else:
                    assert backend[1] in ("NVENC","VA-API"), "Hardware encoding unavailable. Try --cpu."
                if backend[1]=="VA-API":
                    engine="vaapi"
                tag=f"-{fps}fps" if fps!=60 else ""
                if SOURCE_HZ!=DEFAULT_HZ:tag+=f"-{SOURCE_HZ}hz"
                if WIDTH!=1920:tag+="-"+SIZE
                if netem:tag+="-netem"
                if WAYLAND:tag+="-"+DESKTOP
                if IDLE:tag+="-idle"
                if PANELS:tag+="-panels"
                if SETTLE:tag+="-settle"
                if REPAINT:tag+="-repaint"
                if "browserDisplay" in data or "outerDisplay" in data:tag+="-xorg120" if "--xorg120" in sys.argv else "-xvfb"
                if POINTER:tag+="-pointer"
                if SCALED:tag+="-scaled"
                if WINDOW:tag+="-window"
                if STAGES:tag+="-stages"
                if "--slow-display" in sys.argv:tag+="-slow"
                if "--slow-source" in sys.argv:tag+="-overdraw"
                if transfer:tag+="-"+transfer.mode
                base=Path(os.getenv("RAYDESK_RESULT", ART/f"{display}-{engine}-{mode}{tag}"))
                base.parent.mkdir(parents=True,exist_ok=True)
                data.update(encoder=backend[1], targetFps=fps,targetMbps=mbps,sourceHz=SOURCE_HZ)
                data["desktop"]=DESKTOP
                data["cpuSet"]=sorted(os.sched_getaffinity(0))
                data["controller"]=("gpui-sway" if SWAY_VIEWER else "gpui-x11" if viewer=="native"
                                    else ("firefox" if FIREFOX else "chromium")+("-window" if "--headed" in sys.argv else "-callback"))
                data["workload"]="idle" if IDLE else "repaint" if REPAINT else "panels" if PANELS else "pointer" if POINTER else "motion"
                if REPAINT:
                    assert len(data["intervals"])==COUNT, "Each isolated press should produce one new picture"
                    if STAGES:assert len(data["sourceIntervals"])==COUNT-1
                data["hostRSS_MiB"]=rss(endpoint.pid)
                data["samples"]=len(data["ssimY"]) if IDLE else COUNT
                data["netem"]=netem
                if OUTAGE or DATA_OUTAGE:
                    gate=Path(os.environ["OUTAGE_GATE"])
                    data["outageMs"]=((gate/"up").stat().st_mtime_ns-(gate/"down").stat().st_mtime_ns)/1e6
                    data["netem"]["outage"]="data-1200ms" if DATA_OUTAGE else "500ms"
                    data["interruptedMs"]=data["rt"][COUNT//2]
                    if DATA_OUTAGE:
                        dropped=re.search(r"dropped (\d+)",(gate/"counters").read_text())
                        assert dropped and int(dropped[1])>0,"The data channel was not interrupted"
                        end=(gate/"up").stat().st_mtime
                        during=[latency for t,latency in zip(sent_at[COUNT//2:],data["rt"][COUNT//2:]) if t<end]
                        data["pausedInputs"]=len(during)
                        data["pausedMaxMs"]=max(during)
                        if STAGES:
                            paused=slice(COUNT//2,COUNT//2+len(during))
                            data["pausedToAppMs"]=max(data["toApp"][paused])
                            data["pausedToViewerMs"]=max(data["toViewer"][paused])
                report={k:summary(v,4 if k=="ssimY" else 2) if isinstance(v,list) and k not in ("videoSizes","cpuSet") else round(v,2) if isinstance(v,float) else v for k,v in data.items()}
                print(json.dumps(report,ensure_ascii=False,indent=2))
                def publish():
                    # Only complete runs with passing assertions may enter the pooled results.
                    tmp=base.with_suffix(".pending.json")
                    tmp.write_text(json.dumps(data,indent=2))
                    base.with_suffix(".summary.json").write_text(json.dumps(report,ensure_ascii=False,indent=2)+"\n")
                    tmp.replace(base.with_suffix(".json"))
                assert (data["width"],data["height"])==(WIDTH,HEIGHT)
                if IDLE:
                    assert data["idleMbps"] < 1, "Excessive idle bandwidth"
                    if os.getenv("MIN_SSIM_Y"):
                        assert min(data["ssimY"][2:]) >= float(os.environ["MIN_SSIM_Y"]), "Poor idle quality"
                        assert data["settledY"] >= float(os.environ["MIN_SSIM_Y"]), "Poor quality after repaint"
                    publish()
                    return
                assert len(data["rt"])==COUNT
                if DATA_OUTAGE:
                    if transfer:
                        assert data["transferSamples"]>COUNT//2, "File transfer ended before the interruption"
                    assert 1150<=data["outageMs"]<1500, "Unstable data interruption"
                    assert data["pausedInputs"]>=4 and data["pausedMaxMs"]<160, "Delayed input during data interruption"
                if OUTAGE:
                    assert 480<=data["outageMs"]<750, "Unstable outage duration"
                    assert data["outageMs"]-70<data["interruptedMs"]<800, "Slow input recovery after the simulated outage"
                    assert max(data["intervals"])>420, "Missing presentation gap"
                    if viewer=="browser":
                        assert 0<data["refreshRequests"]<=12, "Missing or excessive refresh requests during a video stall"
                    if "keyframes" in data:
                        repaired=data["nack"]>0 and data["lost"]<=0
                        assert repaired or data["keyframes"]>0, "Missing retransmission or keyframe recovery"
                if SETTLE:
                    sizes=data["videoSizes"]
                    assert sizes[0]==sizes[-1]==SIZE and len(set(sizes))>=2, f"Missing adaptive recovery {sizes}"
                    assert data["settledY"]>.88, "Settled image lost detail"
                if os.getenv("REQUIRE_FULL_SIZE"):
                    assert set(data["videoSizes"])=={SIZE}, "Unexpected downscaling"
                if os.getenv("CHECK_STEADY_STREAM"):
                    assert data["elapsed"]>10 and data["lost"]==0 and data["pli"]==0
                    assert data["keyframes"]==0, "Unrequested keyframes on a clean link"
                if netem and netem["DELAY"].endswith("ms"):
                    floor=2*float(netem["DELAY"][:-2])
                    assert min(data["rt"]) >= floor, "Response faster than simulated RTT"
                if os.getenv("MIN_SSIM_Y"):
                    assert report["ssimY"]["p50"] >= float(os.environ["MIN_SSIM_Y"]), "Image quality too low"
                if os.getenv("MIN_FPS"):
                    assert data["distinctFps"] >= float(os.environ["MIN_FPS"]), "Too few distinct frames"
                if os.getenv("MAX_REPEAT_HZ"):
                    assert "changedHz" in data, "Missing capture rates"
                    repeat = [a-b for a,b in zip(data["encodedHz"],data["changedHz"])]
                    assert max(repeat) <= float(os.environ["MAX_REPEAT_HZ"]), f"High repeat rate {repeat}"
                if os.getenv("MAX_WIRE_MBPS"):
                    assert data["wireMbps"]<=float(os.environ["MAX_WIRE_MBPS"]), "Excessive network traffic"
                if os.getenv("MAX_AVG_ENCODE_MS"):
                    assert report["encodeAvgMs"]["p50"]<=float(os.environ["MAX_AVG_ENCODE_MS"]), "Excessive encoding time"
                if os.getenv("MAX_UDP_DROPS"):
                    assert sum(data["udpReceiveDrops"])<=int(os.environ["MAX_UDP_DROPS"]), "UDP receive buffer overflow"
                if os.getenv("MAX_P95_MS"):
                    if transfer:
                        assert report["transferRt"]["p95"] <= float(os.environ["MAX_P95_MS"]), "Too slow during transfer"
                    assert report["rt"]["p95"] <= float(os.environ["MAX_P95_MS"]), "Response too slow"
                publish()

if __name__=="__main__":
    main()
