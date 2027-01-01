"""Owns an X11 clipboard the way applications do: several formats, large ones in parts.

usage: clipboard_owner.py DISPLAY [--pause SECONDS] FORMAT=FILE ...
Prints "ready" once it owns the clipboard and ends when another application copies something."""
import sys
import time
from pathlib import Path

from Xlib import X, Xatom
from Xlib.display import Display
from Xlib.protocol.event import SelectionNotify

PART = 64 * 1024


def own(display, formats, pause=0.0):
    x11 = Display(display)
    atom = x11.intern_atom
    window = x11.screen().root.create_window(0, 0, 1, 1, 0, X.CopyFromParent)
    contents = {atom(name): data for name, data in formats.items()}
    parts = {}
    window.set_selection_owner(atom("CLIPBOARD"), X.CurrentTime)
    x11.sync()
    print("ready", flush=True)
    while True:
        event = x11.next_event()
        if event.type == X.SelectionClear:
            return
        if event.type == X.SelectionRequest:
            requestor, target, place = event.requestor, event.target, event.property
            if target == atom("TARGETS"):
                requestor.change_property(place, Xatom.ATOM, 32, [target, *contents])
            elif (data := contents.get(target)) is None:
                place = X.NONE
            elif len(data) <= PART:
                time.sleep(pause)
                requestor.change_property(place, target, 8, data)
            else:
                requestor.change_attributes(event_mask=X.PropertyChangeMask)
                requestor.change_property(place, atom("INCR"), 32, [len(data)])
                parts[requestor.id, place] = target, data
            requestor.send_event(SelectionNotify(
                time=event.time, requestor=requestor, selection=event.selection,
                target=target, property=place))
            x11.flush()
        elif event.type == X.PropertyNotify and event.state == X.PropertyDelete:
            key = event.window.id, event.atom
            if key in parts:
                target, data = parts[key]
                time.sleep(pause)
                event.window.change_property(event.atom, target, 8, data[:PART])
                x11.flush()
                if data:
                    parts[key] = target, data[PART:]
                else:
                    del parts[key]


if __name__ == "__main__":
    display, *rest = sys.argv[1:]
    pause = 0.0
    if rest[0] == "--pause":
        pause, rest = float(rest[1]), rest[2:]
    own(display, {name: Path(path).read_bytes() for name, path in (v.rsplit("=", 1) for v in rest)}, pause)
