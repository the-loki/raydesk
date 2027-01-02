"""Presses keys like somebody at the computer, where no X server can be asked to."""
import fcntl
import os
import struct
import time

KEYS = {"Escape": 1, "Tab": 15, "shift": 42, "space": 57}
device = os.open("/dev/uinput", os.O_WRONLY)
fcntl.ioctl(device, 0x40045564, 1)  # keys
for code in range(1, 60):
    fcntl.ioctl(device, 0x40045565, code)
fcntl.ioctl(device, 0x405C5503, struct.pack("4H80sI", 6, 1, 1, 1, b"Somebody at the computer", 0))
fcntl.ioctl(device, 0x5501)  # create
time.sleep(1)


def put(code, down):
    os.write(device, struct.pack("2q2Hi", 0, 0, 1, code, down) + struct.pack("2q2Hi", 0, 0, 0, 0, 0))
    time.sleep(.03)


def press(*names):
    for name in names:
        codes = [KEYS[key] for key in name.split("+")]
        for code in codes:
            put(code, 1)
        for code in reversed(codes):
            put(code, 0)
        time.sleep(.3)
