"""Make a standalone, offline viewer for a pooled benchmark result."""
import json
from pathlib import Path
import sys


def generate(source, output):
    root = Path(__file__).resolve().parents[1]
    data = json.loads(source.read_text(encoding="utf-8"))
    if not data:
        raise ValueError("No scenarios to display")
    # Keep measurements as data, even if a test name includes HTML.
    payload = json.dumps(data,ensure_ascii=False,allow_nan=False,separators=(",",":")).replace("<",r"\u003c")
    template = (root/"tests/perf/report.html").read_text(encoding="utf-8")
    logo = (root/"web/logo.svg").read_text(encoding="utf-8")
    output.write_text(template.replace("<!--logo-->",logo).replace("<!--measurements-->",payload),encoding="utf-8")


if __name__=="__main__":
    generate(Path(sys.argv[1]),Path(sys.argv[2]))
