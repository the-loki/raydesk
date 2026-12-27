"""Pool input samples, preserve the slow run and avoid averaging percentiles."""
from results import combined, capture_rates, decoder_rates

rates = capture_rates("""
H.264 x264 1920x1080 60fps
fps=60.0 capture=3.3ms encode=1.2ms video=2.2Mbit/s received=45.0 changed=38.5 overwritten=2.0
fps=60.1 capture=3.1ms encode=1.1ms video=2.3Mbit/s received=44.8 changed=39.0 overwritten=2.2
""")
assert rates == {"encodedHz":[60.,60.1],"receivedHz":[45.,44.8],"changedHz":[38.5,39.],"overwrittenHz":[2.,2.2],
                 "captureAvgMs":[3.3,3.1],"encodeAvgMs":[1.2,1.1],"codecMbps":[2.2,2.3]}
assert capture_rates("Waiting for a display") == {}

render = decoder_rates('''
Video decoder NVDEC
decoded=30 decode_us=90000 queue_us=6000 direct=20 eligible=28
decoded=70 decode_us=210000 queue_us=44000 direct=55 eligible=68
''')
assert render == dict(decodeAvg=3., decodeQueueAvg=.5, directPct=78.125)
assert not decoder_rates("No frames yet")
assert "directPct" not in decoder_rates("decoded=5 decode_us=200 queue_us=7 direct=0 eligible=0")

def run(fps, delays, quality):
    return dict(distinctFps=fps, rt=delays, ssimY=quality, samples=len(delays),
                usage={"host":{"pssMiB":100,"cpuCores":1},"controller":{"pssMiB":200,"cpuCores":2}},
                targetFps=60, targetMbps=30, encoder="NVENC", route="direct", netem={})

a = run(55, [1,2,3,4,5], [.97,.98])
b = run(59, [1,1,1,1,90], [.95,.96])
a["wireMbps"], b["wireMbps"] = 10.75,17.86
a["videoSizes"], b["videoSizes"] = ["1920x1080"], ["1920x1080","960x540","1920x1080"]
summary = combined([a,b])
assert summary["runs"] == 2 and summary["samples"] == 10
assert summary["fps"] == [55,59]
assert summary["wireMbps"] == [10.75,17.86]
assert summary["videoSizes"] == ["1920x1080","960x540"]
assert summary["resizedRuns"] == 1
assert summary["rt"]["p95"] == 90
assert summary["ssimY"]["p50"] == .97
assert summary["pssMiB"] == {"host":100,"controller":200}
assert "loadByRun" not in summary
assert "udpReceiveDrops" not in summary
drops = combined([{**a, "udpReceiveDrops":[0,0,18,0,2]}, {**b, "udpReceiveDrops":[0,0,0,0,0]}])
assert drops["udpReceiveDrops"] == 20 and drops["inputsWithDrops"] == 2
clean = combined([{**a, "udpReceiveDrops":[0]*5}])
assert clean["udpReceiveDrops"] == 0 and clean["inputsWithDrops"] == 0
assert "udpReceiveDrops" not in combined([a,{**b,"udpReceiveDrops":[0]*5}])
load = combined([{**a,"usage":{**a["usage"],"system":{"otherCores":.2,"pressurePct":2.4}}},
                 {**b,"usage":{**b["usage"],"system":{"otherCores":1.8,"pressurePct":15.}}}])
assert [r["otherCores"] for r in load["loadByRun"]] == [.2,1.8]
assert [r["p95"] for r in load["loadByRun"]] == [5,90]
assert [r["fps"] for r in load["loadByRun"]] == [55,59]
assert [r["pressurePct"] for r in load["loadByRun"]] == [2.4,15.]
idle = combined([dict(samples=20, usage={**a["usage"], "system":{"busyCores":.3}})])
assert idle["loadByRun"] == [{"busyCores":.3}]
display = combined([{**a, "inputOnlyFrames":10, "visibleFps":60.0},
                    {**b, "inputOnlyFrames":1, "visibleFps":59.5}])
assert display["fps"] == [55,59]
assert display["visibleFps"] == [59.5,60]
assert display["inputOnlyFrames"] == [1,10]
decoder = combined([{**a,"decodeAvg":2.5,"jitterAvg":3.1,"drop":0,"lost":1},
                    {**b,"decodeAvg":2.3,"jitterAvg":4.7,"drop":2,"lost":0}])
assert decoder["jitterAvg"]==[3.1,4.7] and decoder["drop"]==[0,2] and decoder["lost"]==[0,1]
assert combined([{**a, "decoder":"NVDEC"},{**b, "decoder":"NVDEC"}])["decoder"] == "NVDEC"
drop = combined([{**a,"interruptedMs":577.2,"outageMs":504.1,"nack":5},
                 {**b,"interruptedMs":801.3,"outageMs":510.0,"nack":2}])
assert drop["interruptedMs"]==[577.2,801.3]
assert drop["outageMs"]==[504.1,510.0]
assert drop["nack"]==[2,5]
pause=combined([{**a,"pausedInputs":4,"pausedMaxMs":247.5,"pausedToAppMs":207.2,"pausedToViewerMs":43.23},
                {**b,"pausedInputs":5,"pausedMaxMs":211.3,"pausedToAppMs":156.66,"pausedToViewerMs":56.08}])
assert pause["pausedInputs"]==[4,5] and pause["pausedMaxMs"]==[211.3,247.5]
assert pause["pausedToAppMs"]==[156.66,207.2] and pause["pausedToViewerMs"]==[43.23,56.08]
clock=combined([{**a,"browserDisplay":"Xorg 120 Hz","animationHz":119.8,"receivedFps":114,"decodeFps":111},
                {**b,"browserDisplay":"Xorg 120 Hz","animationHz":119.2,"receivedFps":115,"decodeFps":113}])
assert clock["browserDisplay"]=="Xorg 120 Hz" and clock["animationHz"]==[119.2,119.8]
assert clock["receivedFps"]==[114,115] and clock["decodeFps"]==[111,113]
for key,left,right in [("encoder","NVENC","x264"), ("sourceHz",120,60),
                       ("browserDisplay","Xorg 120 Hz","Xvfb"),
                       ("outerDisplay","Xorg 120 Hz","Xvfb"),
                       ("swayRefreshHz",120,60),
                       ("decoder","NVDEC","OpenH264"),
                       ("cpuSet",[4,5,6,7],[0,1,2,3,4,5,6,7]),
                       ("controller","gpui-x11","gpui-sway"),
                       ("workload","repaint","motion"), ("desktop","x11","sway")]:
    try:
        combined([{**a,key:left},{**b,key:right}])
    except ValueError as e:
        assert key in str(e)
    else:
        raise AssertionError(f"Mixed {key} in one result")
print("Pooled latency, comparable runs, memory and frame rate range passed.")
