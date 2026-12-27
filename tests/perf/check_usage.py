"""Count CPU time, shared memory proportion and resident memory of a process."""
import os
import time
from pathlib import Path
from tempfile import TemporaryDirectory
from usage import CpuLoad, Usage, named, udp_receive_drops

measurement = Usage([os.getpid()])
start = time.process_time()
pixels = bytearray(1920 * 1080 * 4)
while time.process_time() - start < .12:
    pixels[0] += 0
result = measurement.report()
assert result["processes"] == 1
assert result["rssMiB"] >= result["pssMiB"] - 1
assert result["pssMiB"] >= 7
assert result["cpuSeconds"] >= .10
assert 0 < result["cpuCores"] < 1.5
# Browser workers change the process name but still execute the browser binary.
assert os.getpid() in named(Path("/proc/self/exe").resolve().name)
print("CPU time, proportional memory and executable matching passed.")

with TemporaryDirectory() as tmp:
    root = Path(tmp)
    snmp = root/"snmp"
    snmp.write_text("Ip: InReceives\nIp: 180\nUdp: InErrors RcvbufErrors SndbufErrors\n"
                    "Udp: 32 18 6\nUdpLite: RcvbufErrors\nUdpLite: 64\n")
    assert udp_receive_drops(snmp) == 18
    assert isinstance(udp_receive_drops(), int)
    stats = root/"stat"
    (root/"cpu.stat").write_text("usage_usec 1000000\nuser_usec 200000\n")
    (root/"cpu.pressure").write_text("some avg10=0.21 total=500000\nfull avg10=0.00 total=9000\n")
    stats.write_text("cpu4 0 0 0 0 0 0 0 0 0 0\ncpu7 0 0 0 0 0 0 0 0 0 0\n")
    monitor = CpuLoad({4,7}, stats, root, now=lambda:10)
    hz = os.sysconf("SC_CLK_TCK")
    # Ignore CPUs outside the set, idle time, iowait and already included guest time.
    stats.write_text("cpu1 700 0 0 0 0 0 0 0 0 0\n"
                     f"cpu4 {hz} 0 {hz} 400 60 0 0 0 80 0\n"
                     f"cpu7 0 {hz} 0 400 0 0 0 0 0 0\n")
    (root/"cpu.stat").write_text("usage_usec 3000000\n")
    (root/"cpu.pressure").write_text("some avg10=1.30 total=750000\nfull avg10=0.00 total=15000\n")
    assert monitor.report(now=lambda:12) == dict(busyCores=1.5, containerCores=1., otherCores=.5, pressurePct=12.5)
    (root/"cpu.pressure").unlink()
    (root/"cpu.stat").unlink()
    assert monitor.report(now=lambda:12) == {"busyCores":1.5}
    stats.unlink()
    assert monitor.report(now=lambda:12) == {}
print("CPU set, container use, outside load and scheduling pressure passed.")
