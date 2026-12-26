"""Reproduce a slow virtual monitor. Only run on the benchmark's private Xvfb."""
import os
import time
from Xlib.display import Display

assert os.environ["DISPLAY"] == ":92"
monitor = Display()
while True:
    monitor.grab_server()
    monitor.sync()
    time.sleep(.013)
    monitor.ungrab_server()
    monitor.sync()
    time.sleep(.0005)
