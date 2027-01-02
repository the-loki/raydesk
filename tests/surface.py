"""An isolated desktop with a known, externally observable response to input."""
import tkinter as tk
import os
from pathlib import Path

root = tk.Tk()
root.overrideredirect(True)
root.geometry(f"{root.winfo_screenwidth()}x{root.winfo_screenheight()}+0+0")
root.configure(background="#204cdb")
root.bind("<ButtonPress-1>", lambda e: root.configure(background="#12bb54"))
root.bind("<KeyPress-x>", lambda e: root.configure(background="#e52f2f"))
if path := os.getenv("TEST_PASTED"):
    def track(e):
        with Path(path).with_name("buttons").open("a") as f:
            f.write(f"{e.type.name} {e.x_root} {e.y_root}\n")
    root.bind("<ButtonPress-1>", track, add="+")
    root.bind("<ButtonRelease-1>", track)
    root.bind("<ButtonPress-3>", track)
    root.bind("<ButtonRelease-3>", track)
    root.bind("<ButtonPress-5>", track)
    def copied(e):
        root.clipboard_clear()
        root.clipboard_append("remote selection")
    root.bind("<Control-c>", copied)
    root.bind("<Control-x>", copied)
    def pasted(e):
        try:
            text = root.clipboard_get(type="UTF8_STRING")
        except tk.TclError:
            text = "missing clipboard"
        temporary = Path(path).with_suffix(".new")
        temporary.write_text(text)
        temporary.replace(path)
    root.bind("<Control-v>", pasted)
    def typed(e):
        with Path(path).with_name("typed").open("a") as f:
            f.write("t")
    root.bind("<KeyPress-t>", typed)
# Like a game and its menu.
root.bind("<KeyPress-h>", lambda e: root.configure(cursor="none"))
root.bind("<KeyPress-Escape>", lambda e: root.configure(cursor=""))
root.focus_force()
root.mainloop()
