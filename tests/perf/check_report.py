"""Pool input samples, preserve the slow run and avoid averaging percentiles."""
from results import combined

def run(fps, delays, quality):
    return dict(distinctFps=fps, rt=delays, ssimY=quality, samples=len(delays),
                usage={"host":{"pssMiB":100,"cpuCores":1},"controller":{"pssMiB":200,"cpuCores":2}},
                targetFps=60, targetMbps=30, encoder="NVENC", route="direct", netem={})

a = run(55, [1,2,3,4,5], [.97,.98])
b = run(59, [1,1,1,1,90], [.95,.96])
summary = combined([a,b])
assert summary["runs"] == 2 and summary["samples"] == 10
assert summary["fps"] == [55,59]
assert summary["rt"]["p95"] == 90
assert summary["ssimY"]["p50"] == .97
assert summary["pssMiB"] == {"host":100,"controller":200}
for key,left,right in [("encoder","NVENC","x264"), ("sourceHz",120,60),
                       ("workload","repaint","motion"), ("desktop","x11","sway")]:
    try:
        combined([{**a,key:left},{**b,key:right}])
    except ValueError as e:
        assert key in str(e)
    else:
        raise AssertionError(f"Mixed {key} in one result")
print("Pooled latency, comparable runs, memory and frame rate range passed.")
