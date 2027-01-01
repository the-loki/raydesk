"""A full screen text editor whose text is always in a file. Creating "clear" beside it empties it."""
import sys
import tkinter as tk
from pathlib import Path

path = Path(sys.argv[1])
clear = path.with_name("clear")
root = tk.Tk()
root.overrideredirect(True)
root.geometry(f"{root.winfo_screenwidth()}x{root.winfo_screenheight()}+0+0")
text = tk.Text(root, background="#204cdb", foreground="white", insertwidth=0)
text.pack(fill="both", expand=True)


def save():
    if clear.exists():
        text.delete("1.0", "end")
        clear.unlink()
    temporary = path.with_suffix(".new")
    temporary.write_bytes(text.get("1.0", "end-1c").encode())
    temporary.replace(path)
    root.after(20, save)


save()
text.focus_force()
root.mainloop()
