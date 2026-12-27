"""Measure source response after a stalled X server resumes processing requests."""
import os
import subprocess
import time
from Xlib import display, X, XK
from Xlib.ext import xtest

d = display.Display()
root = d.screen().root
key = d.keysym_to_keycode(XK.string_to_keysym("x"))
updates=os.environ["KEY_LOG"]+".updates"
process = subprocess.Popen(["target/qa/motion"],env={**os.environ,"SOURCE_HZ":"240","MOTION_LOG":updates})
try:
    time.sleep(.5)
    assert root.get_image(16,52,1,1,X.ZPixmap,0xffffffff).data[2] > 180
    d.grab_server()
    d.sync()
    time.sleep(.8)
    pressed = time.monotonic()
    xtest.fake_input(d,X.KeyPress,key)
    xtest.fake_input(d,X.KeyRelease,key)
    d.ungrab_server()
    d.flush()
    while root.get_image(16,52,1,1,X.ZPixmap,0xffffffff).data[1] < 180:
        if time.monotonic() - pressed > 1:
            raise TimeoutError("Motion generator did not acknowledge input")
        time.sleep(.001)
    delay = 1000*(time.monotonic()-pressed)
    print(f"Source input after X server resumed took {delay:.2f} ms")
    with open(os.environ["KEY_LOG"]) as trace:
        logs = [float(line) for line in trace]
    assert len(logs)==1 and pressed <= logs[0] <= time.monotonic()
    with open(updates) as trace:
        frames = [float(line) for line in trace]
    assert len(frames)>3 and all(a<b for a,b in zip(frames, frames[1:]))
    assert not any(pressed-.5 < t < pressed for t in frames), "Update counted while the display was blocked"
    assert delay < 50, "Motion generator queued stale repaints"
finally:
    process.terminate()
    process.wait()

# Only a new matching pointer position may advance the displayed serial.
process=subprocess.Popen(["target/qa/motion"],env={**os.environ,"POINTER_MARKER":"1","STILL_DESKTOP":"1"})

def serial():
    line=root.get_image(0,52,192,1,X.ZPixmap,0xffffffff).data
    return sum((line[(72+i*16)*4+1]>130)<<i for i in range(8))

try:
    time.sleep(.4)
    xtest.fake_input(d,X.MotionNotify,x=256+2*73*5,y=420)
    xtest.fake_input(d,X.KeyPress,key)
    xtest.fake_input(d,X.KeyRelease,key)
    d.sync()
    time.sleep(.08)
    assert serial()==0, "Incorrect cursor position or a keystroke triggered a pointer measurement"
    for index in range(1,4):
        for repeat in range(2):
            xtest.fake_input(d,X.MotionNotify,x=256+index*73*5-repeat,y=420+200*(index%2))
        d.sync()
        until=time.monotonic()+1
        while serial()!=index:
            assert time.monotonic()<until, "Missing pointer position"
            time.sleep(.001)
    print("Matched three remote pointer positions and ignored duplicates.")
finally:
    d.close()
    process.terminate()
    process.wait()
