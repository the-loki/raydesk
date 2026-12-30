"""What one measurement runs, from its command line and environment."""
import os
import sys

COUNT=int(os.getenv("SAMPLES","100"))
DEFAULT_HZ=240 if int(os.getenv("FPS","60"))>60 else 120
SOURCE_HZ=int(os.getenv("SOURCE_HZ",DEFAULT_HZ))
assert SOURCE_HZ in (60,120,240)
IDLE="--idle" in sys.argv
REPAINT="--repaint" in sys.argv
POINTER="--pointer" in sys.argv
SCALED="--scaled" in sys.argv
WINDOW="--window" in sys.argv
STAGES="--stages" in sys.argv
FIREFOX="--firefox" in sys.argv
SWAY="--sway" in sys.argv
SWAY_VIEWER="--sway-viewer" in sys.argv
PANELS="--panels" in sys.argv
SETTLE="--settle" in sys.argv
OUTAGE="--outage" in sys.argv
PORTAL=os.getenv("PORTAL_SOURCE")
WAYLAND=bool(PORTAL) or SWAY
DESKTOP=os.environ["PORTAL_TEST_DESKTOP"].lower() if PORTAL else "sway" if SWAY else "x11"
SIZE=os.getenv("VIDEO_SIZE","1920x1080")
WIDTH,HEIGHT=map(int,SIZE.split("x"))
