"""Measure only processes present at both ends of the timed interval."""
import os
from pathlib import Path
import time


def udp_receive_drops(stats=Path("/proc/net/snmp")):
    """Count IPv4 UDP datagrams dropped at a full receive buffer in this network namespace."""
    keys, values = (line.split() for line in stats.read_text().splitlines() if line.startswith("Udp:"))
    return int(values[keys.index("RcvbufErrors")])


def named(command):
    for comm in Path("/proc").glob("[0-9]*/comm"):
        try:
            if comm.read_text().strip() == command or (comm.parent / "exe").readlink().name == command:
                yield int(comm.parent.name)
        except (FileNotFoundError, PermissionError, ProcessLookupError):
            pass


def desktop(sharing):
    """The desktop programs that share a machine from the command line, or those with a window."""
    for pid in named("raydesk"):
        try:
            if (b"run" in Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")) == sharing:
                yield pid
        except (FileNotFoundError, ProcessLookupError):
            pass


def ticks(pid):
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")",1)[1].split()
    return int(fields[11]) + int(fields[12])


class CpuLoad:
    """Read counters only at the ends of a timed run, without sampling other processes."""

    def __init__(self, cores=None, stats=Path("/proc/stat"), group=None, now=time.monotonic):
        self.cpus = {f"cpu{n}" for n in (cores or os.sched_getaffinity(0))}
        self.stats = stats
        self.group = group
        if group is None and self.read(Path("/proc/self/cgroup")).strip() == "0::/":
            self.group = Path("/sys/fs/cgroup")
        self.initial = self.counters()
        self.start = now()

    @staticmethod
    def read(path):
        try:
            return path.read_text()
        except OSError:
            return ""

    def counters(self):
        counts = {}
        busy = {}
        for line in self.read(self.stats).splitlines():
            row = line.split()
            if row and row[0] in self.cpus and len(row) >= 9:
                # user (including guest), nice, system, IRQ, softirq and steal
                busy[row[0]] = sum(int(row[i]) for i in (1,2,3,6,7,8))
        if busy.keys() == self.cpus:
            counts["busyCores"] = sum(busy.values()) / os.sysconf("SC_CLK_TCK")
        if self.group:
            for line in self.read(self.group/"cpu.stat").splitlines():
                if line.startswith("usage_usec "):
                    counts["containerCores"] = int(line.split()[1]) / 1e6
            for line in self.read(self.group/"cpu.pressure").splitlines():
                if line.startswith("some ") and "total=" in line:
                    counts["pressurePct"] = int(line.split("total=")[1]) / 1e4
        return counts

    def report(self, now=time.monotonic):
        elapsed = now() - self.start
        delta = {key:round((value-self.initial[key])/elapsed,3)
                 for key,value in self.counters().items()
                 if key in self.initial and value >= self.initial[key] and elapsed > 0}
        if "busyCores" in delta and "containerCores" in delta:
            delta["otherCores"] = max(0,round(delta["busyCores"]-delta["containerCores"],3))
        return delta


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
