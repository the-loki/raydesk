"""Pool repeated observations of the same scenario and preserve run-to-run variation."""
import json
import re
from pathlib import Path
from statistics import median
import sys

RATES = ("encodedHz", "captureAvgMs", "encodeAvgMs", "codecMbps", "receivedHz", "changedHz", "overwrittenHz")


def capture_rates(trace):
    lines = re.findall(r"^fps=([\d.]+) capture=([\d.]+)ms encode=([\d.]+)ms video=([\d.]+)Mbit/s"
                       r" received=([\d.]+) changed=([\d.]+) overwritten=([\d.]+)$",
                        trace,re.MULTILINE)
    return {key:list(map(float,values)) for key,values in zip(RATES,zip(*lines))}


def decoder_rates(trace):
    lines=re.findall(r"^decoded=(\d+) decode_us=(\d+) queue_us=(\d+) direct=(\d+) eligible=(\d+)$",trace,re.M)
    if not lines:
        return {}
    count,decode,queue,direct,eligible=(sum(map(int,values)) for values in zip(*lines))
    rates=dict(decodeAvg=decode/count/1000,decodeQueueAvg=queue/count/1000)
    if eligible:
        rates["directPct"]=direct*100/eligible
    return rates


def summary(values, digits=2):
    if not values:
        return {}
    ordered = sorted(values)
    return {f"p{p}":round(ordered[int((len(ordered)-1)*p/100+.5)],digits)
            for p in (50,90,95,99,100)}


def combined(runs):
    first = runs[0]
    result = {"runs":len(runs), "samples":sum(r["samples"] for r in runs)}
    for key in ("cpuSet","targetFps","targetMbps","sourceHz","browserDisplay","outerDisplay","swayRefreshHz",
                "workload","desktop","controller","encoder","decoder","width","height","presentedWidth",
                "presentedHeight","transfer","transferBytes","netem"):
        if any(r.get(key) != first.get(key) for r in runs):
            raise ValueError(f"Non-comparable {key}")
        if key in first:
            result[key] = first[key]
    route = str(first.get("route","")).split(" ")[0]
    if any(str(r.get("route","")).split(" ")[0] != route for r in runs):
        raise ValueError("Different connection paths")
    result["route"] = route
    if all("videoSizes" in r for r in runs):
        result["videoSizes"] = list(dict.fromkeys(size for r in runs for size in r["videoSizes"]))
        result["resizedRuns"] = sum(len(set(r["videoSizes"])) > 1 for r in runs)
    for key in ("rt","intervals","sourceIntervals","toApp","redraw","toHost","toViewer","transferRt","ssimY",*RATES):
        if key in RATES and not all(key in r for r in runs):
            continue
        if key in first:
            if key == "rt" and any(r["samples"] != len(r[key]) for r in runs):
                raise ValueError("Incomplete sample count")
            result[key] = summary([x for r in runs for x in r[key]],4 if key=="ssimY" else 2)
    for key in ("distinctFps","visibleFps","inputOnlyFrames","sourceFps","animationHz","receivedFps","decodeFps","decodeAvg","decodeQueueAvg","directPct","jitterAvg","drop","lost","callbacksPerSec","transferSeconds",
                "idleMbps","settledY","wireMbps","outageMs","interruptedMs","pausedInputs","pausedMaxMs",
                "pausedToAppMs","pausedToViewerMs","nack","keyframes","pli"):
        if all(r.get(key) is not None for r in runs):
            values = [r[key] for r in runs]
            result["fps" if key == "distinctFps" else key] = [round(min(values),4),round(max(values),4)]
    if all("udpReceiveDrops" in r for r in runs):
        drops = [n for r in runs for n in r["udpReceiveDrops"]]
        result.update(udpReceiveDrops=sum(drops), inputsWithDrops=sum(n>0 for n in drops))
    if "usage" in first:
        for metric in ("pssMiB","cpuCores"):
            result[metric] = {}
            for role in ("host","controller"):
                values = [r["usage"][role][metric] for r in runs]
                result[metric][role] = None if None in values else round(median(values),3)
        if any(r["usage"].get("system") for r in runs):
            result["loadByRun"] = []
            for r in runs:
                row = dict(r["usage"].get("system",{}))
                if r.get("rt"):
                    latency = summary(r["rt"])
                    row.update({key:latency[key] for key in ("p50","p95","p99")})
                rate = r.get("distinctFps",r.get("decodeFps"))
                if rate is not None:
                    row["fps"] = round(rate,2)
                result["loadByRun"].append(row)
    return result


if __name__ == "__main__":
    root = Path(sys.argv[1])
    rows = {}
    for directory in sorted(root.glob("*/*")):
        paths = sorted(p for p in directory.glob("*.json") if p.stem.isdecimal())
        if paths:
            rows[str(directory.relative_to(root))] = combined([json.loads(p.read_text()) for p in paths])
    if not rows:
        raise SystemExit("No recorded scenarios")
    (root/"combined.json").write_text(json.dumps(rows, indent=2, ensure_ascii=False)+"\n")
    for name,row in rows.items():
        print(name, row["runs"], row.get("fps",row.get("decodeFps","idle")),
              *[row.get("rt",{}).get(p,"-") for p in ("p50","p95","p99")],row.get("ssimY",{}).get("p50","-"))
