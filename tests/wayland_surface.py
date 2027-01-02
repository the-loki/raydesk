"""Interactive GTK surface on Wayland without an XWayland bridge."""
import gi
from pathlib import Path
import sys

gi.require_version("Gtk","3.0")
from gi.repository import Gtk,Gdk
log=Path(sys.argv[1])
window=Gtk.Window()
window.set_title("Wayland feedback")
window.fullscreen()
css=Gtk.CssProvider()
window.get_style_context().add_provider(css,Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
clipboard=Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)

def pasted(clipboard,text,data):
    tmp=log.with_name("pasted.new")
    tmp.write_text(text or "")
    tmp.replace(log.with_name("pasted"))

def update(color,entry):
    css.load_from_data(("window { background-image:none; background-color:"+color+"; }").encode())
    with log.open("a") as f:
        print(entry,file=f)

def key(window,e):
    update("#e52f2f","key "+Gdk.keyval_name(e.keyval))
    if e.keyval == Gdk.KEY_m:
        # From now on there is a new picture at every refresh.
        window.add_tick_callback(lambda *_: window.queue_draw() or True)
    if e.state & Gdk.ModifierType.CONTROL_MASK:
        if e.keyval in (Gdk.KEY_c, Gdk.KEY_x):
            clipboard.set_text("remote selection",-1)
        elif e.keyval == Gdk.KEY_v:
            clipboard.request_text(pasted,None)

def click(window,e):
    kind="click" if e.button == 1 else f"button {e.button}"
    update("#12bb54",f"{kind} {round(e.x)} {round(e.y)}")

def scroll(window,e):
    update("#12bb54","scroll "+e.direction.value_nick)

window.add_events(Gdk.EventMask.BUTTON_PRESS_MASK | Gdk.EventMask.SCROLL_MASK)
window.connect("button-press-event",click)
window.connect("scroll-event",scroll)
window.connect("key-press-event",key)
window.connect("destroy",Gtk.main_quit)
update("#204cdb","start")
window.show_all()
Gtk.main()
