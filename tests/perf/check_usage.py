"""Count CPU time, shared memory proportion and resident memory of a process."""
import os
import time
from usage import Usage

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
print("CPU time and proportional memory sampling passed.")
