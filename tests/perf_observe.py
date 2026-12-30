"""Reads the controller's screen, sends input and times every visible answer."""
from fractions import Fraction
from pathlib import Path
import os
import subprocess as sp
import sys
import time

from gpui_geometry import direct_surface_bounds
from harness import ART, wait_for
from perf_options import (
    COUNT,
    SOURCE_HZ,
    IDLE,
    REPAINT,
    POINTER,
    SCALED,
    WINDOW,
    STAGES,
    FIREFOX,
    PANELS,
    SETTLE,
    OUTAGE,
    PORTAL,
    WAYLAND,
    WIDTH,
    HEIGHT,
)
from usage import CpuLoad, Usage, desktop, named, udp_receive_drops


def interrupt_link():
    gate=Path(os.environ["OUTAGE_GATE"])
    with (gate/"start").open("w") as trigger:
        trigger.write("go\n")
    deadline=time.monotonic()+2
    while not (gate/"down").exists():
        if time.monotonic()>deadline:raise TimeoutError("Outage did not begin")
        time.sleep(.001)


def media_counters(page):
    return page.evaluate("""async () => {
        const all = await window.measured.getStats()
        const video = [...all.values()].find(s=>s.type==='inbound-rtp' && s.kind==='video')
        return [video.timestamp, video.framesReceived, video.framesDecoded]
    }""")


def rss(pid):
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            if line.startswith("VmRSS:"):return round(int(line.split()[1])/1024,1)


def transmitted_bytes():
    return sum(int(f.read_text()) for f in Path("/sys/class/net").glob("*/statistics/tx_bytes"))


def start_usage():
    return {"system":CpuLoad(), "host":Usage(desktop(sharing=True)),
            "controller":Usage(desktop(sharing=False) if "--native" in sys.argv else
                                named("firefox" if FIREFOX else "chromium"))}


def finish_usage(usage):
    return {role:measurement.report() for role,measurement in usage.items()}


def reference_image():
    from PIL import Image, ImageGrab
    if PORTAL:
        return Image.frombytes("RGB",(WIDTH,HEIGHT),Path(os.environ["WALLPAPER"]).read_bytes(),"raw","BGRX")
    return ImageGrab.grab(xdisplay=os.environ["DISPLAY"])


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


def observe(name,pid=None,begin=None,measured_page=None,window_size=None):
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
        # Browser chrome varies by engine. Find the 144-pixel red marker on screen, clear of the (12..48) FAB.
        data=root.get_image(56,0,1,500,X.ZPixmap,0xffffffff).data
        run=0
        for y in range(500):
            run=run+1 if data[y*4+2]>180 and data[y*4+1]<75 else 0
            if run==128:return y-run+1
    top=(
        direct_surface_bounds(*window_size, source_size=(WIDTH, HEIGHT))[1]
        if (pid and window_size)
        else 0
        if pid
        else wait_for(browser_top)
    )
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
                if OUTAGE and len(delays)==COUNT//2:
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
