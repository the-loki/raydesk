"""Measure the whole session. All displays and files live in the container."""
from pathlib import Path
import json
import os
import re
import sys
import tempfile
import time

from harness import ART, host, network, process, register_host_code, server
from perf_observe import rss
from perf_options import (
    COUNT,
    DEFAULT_HZ,
    DESKTOP,
    FIREFOX,
    HEIGHT,
    IDLE,
    OUTAGE,
    PANELS,
    POINTER,
    PORTAL,
    REPAINT,
    SCALED,
    SETTLE,
    SIZE,
    SOURCE_HZ,
    STAGES,
    SWAY,
    SWAY_VIEWER,
    WAYLAND,
    WIDTH,
    WINDOW,
)
from perf_transfer import BackgroundFile
from perf_viewers import browser, native
from results import capture_rates, summary

HEADED="--headed" in sys.argv
VIEWER="native" if "--native" in sys.argv else "browser"


def check_options(engine,transfer):
    if SWAY_VIEWER:
        assert VIEWER=="native" and not (SCALED or WINDOW)
    if FIREFOX:
        assert VIEWER=="browser" and engine=="cpu", "Use --firefox --cpu for the VP8 test"
    if SETTLE:assert PANELS and not transfer
    if transfer or IDLE or STAGES or REPAINT or SETTLE or POINTER:
        assert VIEWER=="native" or HEADED
    assert not ((IDLE and (transfer or STAGES or REPAINT)) or (REPAINT and transfer))
    if SCALED or WINDOW:assert VIEWER=="native" and not (transfer or IDLE)
    assert not (SCALED and WINDOW)
    if POINTER:
        assert not (WAYLAND or SWAY_VIEWER or SCALED or WINDOW or transfer or IDLE or REPAINT or PANELS)
    if PANELS:assert not (WAYLAND or IDLE or REPAINT)
    if WAYLAND:assert "--slow-source" not in sys.argv


def source_scene(work):
    """The moving desktop on the host: its command, its environment and the host's desktop."""
    scene={"SOURCE_HZ":str(SOURCE_HZ)}
    if POINTER:scene["POINTER_MARKER"]="1"
    if PANELS:scene["PANELS"]="1"
    if IDLE or REPAINT:scene["STILL_DESKTOP"]="1"
    if STAGES:scene.update(KEY_LOG=str(work/"presses"),MOTION_LOG=str(work/"frames"))
    if "--slow-source" in sys.argv:scene["SLOW_SOURCE"]="1"
    if not WAYLAND:
        return ["target/qa/motion"],scene,{}
    desktop={"WAYLAND_DISPLAY":PORTAL or os.environ["SWAY_SOURCE"],"XDG_SESSION_TYPE":"wayland",
             "XDG_CURRENT_DESKTOP":os.getenv("PORTAL_TEST_DESKTOP","sway"),"DISPLAY":""}
    if PORTAL:
        desktop["RAYDESK_CAPTURE"]="portal"
    scene.update(desktop,GDK_BACKEND="wayland")
    if STAGES:scene["DRAW_LOG"]=str(work/"draws")
    return [sys.executable,"tests/perf/wayland_motion.py"],scene,desktop


def dismiss_overview():
    from portal_dialog import xdo
    time.sleep(1)
    xdo("mousemove",WIDTH//2,HEIGHT//2,"key","Escape")
    time.sleep(.6)


def add_stages(data,work,start,pressed):
    """Split every answer into the way to the application, its redraw and the way back."""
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


def host_encoder(trace,fps,engine):
    """The encoder the host reported and every picture size it switched to."""
    backend=re.search(rf"(?:H\.264|VP8) (\S+) {SIZE} (\d+)fps",trace)
    assert backend and int(backend[2]) == fps
    if SWAY:assert "wlroots" in trace, "Expected a native Wayland capture"
    if PORTAL:assert "Wayland · 已授权" in trace, "Expected an authorized portal capture"
    formats=re.findall(r"(?:H\.264|VP8) (\S+) (\d+x\d+) (\d+)fps",trace)
    assert all(codec==backend[1] and int(limit)==fps for codec,size,limit in formats)
    if engine == "cpu":
        assert backend[1]==("libvpx" if FIREFOX else "OpenH264" if "--openh264" in sys.argv else "x264")
    else:
        assert backend[1] in ("NVENC","VA-API"), "Hardware encoding unavailable. Try --cpu."
    return backend[1],[size for codec,size,limit in formats]


def result_path(data,engine,fps,netem,transfer):
    display="window" if HEADED else "vulkan" if "--vulkan" in sys.argv else VIEWER
    if SWAY_VIEWER:
        display="gpui-sway"
    if FIREFOX:
        display="firefox-window" if HEADED else "firefox"
    if data["encoder"]=="VA-API":
        engine="vaapi"
    mode="relay" if "--relay" in sys.argv else "direct"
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
    return Path(os.getenv("RAYDESK_RESULT", ART/f"{display}-{engine}-{mode}{tag}"))


def add_setup(data,fps,mbps,netem,host_pid):
    """Record what was measured beside the measurements."""
    data.update(targetFps=fps,targetMbps=mbps,sourceHz=SOURCE_HZ)
    data["desktop"]=DESKTOP
    data["cpuSet"]=sorted(os.sched_getaffinity(0))
    data["controller"]=("gpui-sway" if SWAY_VIEWER else "gpui-x11" if VIEWER=="native"
                        else ("firefox" if FIREFOX else "chromium")+("-window" if HEADED else "-callback"))
    data["workload"]="idle" if IDLE else "repaint" if REPAINT else "panels" if PANELS else "pointer" if POINTER else "motion"
    if REPAINT:
        assert len(data["intervals"])==COUNT, "Each isolated press should produce one new picture"
        if STAGES:assert len(data["sourceIntervals"])==COUNT-1
    data["hostRSS_MiB"]=rss(host_pid)
    data["samples"]=len(data["ssimY"]) if IDLE else COUNT
    data["netem"]=netem
    if OUTAGE:
        gate=Path(os.environ["OUTAGE_GATE"])
        data["outageMs"]=((gate/"up").stat().st_mtime_ns-(gate/"down").stat().st_mtime_ns)/1e6
        data["netem"]["outage"]="500ms"
        data["interruptedMs"]=data["rt"][COUNT//2]


def summarize(data):
    return {k:summary(v,4 if k=="ssimY" else 2) if isinstance(v,list) and k not in ("videoSizes","cpuSet")
            else round(v,2) if isinstance(v,float) else v for k,v in data.items()}


def check_idle(data):
    assert data["idleMbps"] < 1, "Excessive idle bandwidth"
    if os.getenv("MIN_SSIM_Y"):
        assert min(data["ssimY"][2:]) >= float(os.environ["MIN_SSIM_Y"]), "Poor idle quality"
        assert data["settledY"] >= float(os.environ["MIN_SSIM_Y"]), "Poor quality after repaint"


def check_motion(data,report,netem,transfer):
    assert len(data["rt"])==COUNT
    if OUTAGE:
        assert 480<=data["outageMs"]<750, "Unstable outage duration"
        assert data["outageMs"]-70<data["interruptedMs"]<800, "Slow input recovery after the simulated outage"
        assert max(data["intervals"])>420, "Missing presentation gap"
        if VIEWER=="browser":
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


def publish(base,data,report):
    # Only complete runs with passing assertions may enter the pooled results.
    tmp=base.with_suffix(".pending.json")
    tmp.write_text(json.dumps(data,indent=2))
    base.with_suffix(".summary.json").write_text(json.dumps(report,ensure_ascii=False,indent=2)+"\n")
    tmp.replace(base.with_suffix(".json"))


def main():
    engine="gpu" if "--cpu" not in sys.argv else "cpu"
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
        check_options(engine,transfer)
        with network(work) as net,server(work,net) as url:
            code=register_host_code(url)
            app,scene,desktop=source_scene(work)
            with process(*app,env=scene), (work/"host.log").open("w") as log, host(work,url,code,flags,log,env=desktop) as endpoint:
                try:
                    if DESKTOP=="gnome":
                        dismiss_overview()
                    data=native(url,work,transfer) if VIEWER=="native" else browser(url,transfer)
                    data.pop("sentAt",None)
                    start=data.pop("startedAt",None)
                    pressed=data.pop("pressed",None)
                    if STAGES:
                        add_stages(data,work,start,pressed)
                finally:
                    trace=(work/"host.log").read_text()
                    print(trace)
                    if endpoint.poll() is not None:
                        print("Host exited unexpectedly",endpoint.returncode)
                data["encoder"],data["videoSizes"]=host_encoder(trace,fps,engine)
                data.update(capture_rates(trace))
                base=result_path(data,engine,fps,netem,transfer)
                base.parent.mkdir(parents=True,exist_ok=True)
                add_setup(data,fps,mbps,netem,endpoint.pid)
                report=summarize(data)
                print(json.dumps(report,ensure_ascii=False,indent=2))
                assert (data["width"],data["height"])==(WIDTH,HEIGHT)
                if IDLE:
                    check_idle(data)
                else:
                    check_motion(data,report,netem,transfer)
                publish(base,data,report)

if __name__=="__main__":
    main()
