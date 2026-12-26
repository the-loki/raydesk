"""Native Wayland surface using the same wallpaper and markers as the X11 source."""
import os
from pathlib import Path
import time

import cairo
import gi

gi.require_version("Gtk","3.0")
gi.require_version("Gdk","3.0")
gi.require_foreign("cairo")
from gi.repository import Gtk, Gdk

assert not os.environ.get("DISPLAY")
width,height=map(int,os.environ["VIDEO_SIZE"].split("x"))
hz=int(os.environ["SOURCE_HZ"])
still="STILL_DESKTOP" in os.environ
keys=open(os.environ["KEY_LOG"],"w",buffering=1) if "KEY_LOG" in os.environ else None
updates=open(os.environ["MOTION_LOG"],"w",buffering=1) if "MOTION_LOG" in os.environ else None
draws=open(os.environ["DRAW_LOG"],"w",buffering=1) if "DRAW_LOG" in os.environ else None
pixels=bytearray(Path(os.environ["WALLPAPER"]).read_bytes())
assert len(pixels)==width*height*4
wallpaper=cairo.ImageSurface.create_for_data(pixels,cairo.FORMAT_RGB24,width,height)
start=time.monotonic()
response=0
held=False
previous=-1
drawn=0


def press(window,event):
    global response,held
    if event.keyval==Gdk.KEY_x and not held:
        if keys:print(f"{time.monotonic():.9f}",file=keys)
        held=True
        response=(response+1)&255
        window.queue_draw()


def release(window,event):
    global held
    if event.keyval==Gdk.KEY_x:held=False


def draw(window,ctx):
    global previous,drawn
    tick=response*137 if still else int((time.monotonic()-start)*hz)
    if "PORTAL_SOURCE" in os.environ:tick &= 4095
    ctx.set_source_surface(wallpaper,-(tick*(480//hz)%width),0)
    ctx.get_source().set_extend(cairo.EXTEND_REPEAT)
    ctx.paint()
    ctx.set_source_rgb(*((0,238/255,32/255) if response&1 else (238/255,0,17/255)))
    ctx.rectangle(0,0,192,144)
    ctx.fill()
    tick &= 4095
    for value,bits,x,w,h in [(response,8,64,16,144),(tick^(tick>>1),12,192,48,112)]:
        for i in range(bits):
            c=(value>>i)&1
            ctx.set_source_rgb(c,c,c)
            ctx.rectangle(x+i*w,0,w,h)
            ctx.fill()
    if draws and drawn!=response:
        print(f"{time.monotonic():.9f}",file=draws)
        drawn=response
    if updates and tick!=previous:
        print(f"{time.monotonic():.9f}",file=updates)
    previous=tick
    return True


def redraw(window,clock):
    window.queue_draw()
    return True


window=Gtk.Window()
window.set_title("Wayland motion")
window.fullscreen()
window.connect("key-press-event",press)
window.connect("key-release-event",release)
canvas=Gtk.DrawingArea()
canvas.connect("draw",draw)
window.add(canvas)
window.connect("destroy",Gtk.main_quit)
if not still:window.add_tick_callback(redraw)
window.show_all()
Gtk.main()
