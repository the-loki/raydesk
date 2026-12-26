"""An isolated desktop with a known, externally observable response to input."""
import tkinter as tk

root = tk.Tk()
root.overrideredirect(True)
root.geometry(f"{root.winfo_screenwidth()}x{root.winfo_screenheight()}+0+0")
root.configure(background="#204cdb")
root.bind("<ButtonPress-1>", lambda e: root.configure(background="#12bb54"))
root.bind("<KeyPress-x>", lambda e: root.configure(background="#e52f2f"))
root.focus_force()
root.mainloop()
