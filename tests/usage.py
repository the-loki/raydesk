"""Measure only processes present at both ends of the timed interval."""
import os
from pathlib import Path
import time


def named(command):
    for comm in Path("/proc").glob("[0-9]*/comm"):
        try:
            if comm.read_text().strip() == command or (comm.parent / "exe").readlink().name == command:
                yield int(comm.parent.name)
        except (FileNotFoundError, PermissionError, ProcessLookupError):
            pass


def ticks(pid):
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")",1)[1].split()
    return int(fields[11]) + int(fields[12])


class Usage:
    def __init__(self, pids):
        self.pids = {}
        for pid in pids:
            try:
                self.pids[pid] = ticks(pid)
            except (FileNotFoundError, PermissionError, ProcessLookupError):
                pass
        self.start = time.monotonic()

    def report(self):
        elapsed = time.monotonic() - self.start
        count = used = rss = pss = 0
        complete = True
        for pid, initial in self.pids.items():
            try:
                delta = ticks(pid) - initial
                try:
                    lines = Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines()
                    pss += next(int(s.split()[1]) for s in lines if s.startswith("Pss:"))
                    rss += next(int(s.split()[1]) for s in lines if s.startswith("Rss:"))
                except PermissionError:
                    complete = False
                    lines = Path(f"/proc/{pid}/status").read_text().splitlines()
                    rss += next(int(s.split()[1]) for s in lines if s.startswith("VmRSS:"))
                used += delta
                count += 1
            except (FileNotFoundError, ProcessLookupError, StopIteration):
                pass
        assert count, "No live processes matched"
        cpu = used / os.sysconf("SC_CLK_TCK")
        return {"processes":count, "cpuCores":round(cpu / elapsed,3), "cpuSeconds":round(cpu,3),
                "rssMiB":round(rss/1024,1), "pssMiB":round(pss/1024,1) if complete else None}
