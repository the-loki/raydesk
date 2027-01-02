"""The test that ran before this one has to have used the emulated devices."""
from pathlib import Path

names, seen = {}, set()
for line in Path("target/seat/out/events").read_text().splitlines():
    device, kind, *rest = line.lstrip("-").split(maxsplit=2)
    if kind == "DEVICE_ADDED":
        names[device] = rest[0]
    elif names.get(device, "").startswith("Raydesk "):
        seen.add(kind)
missing = {"KEYBOARD_KEY", "POINTER_MOTION_ABSOLUTE", "POINTER_BUTTON"} - seen
assert not missing, (missing, names)
print("The desktop got its input from the emulated devices.")
