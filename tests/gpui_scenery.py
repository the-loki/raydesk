"""Desktops drawn behind Raydesk's windows, so its screenshots show a lifelike workplace."""
from contextlib import contextmanager
from pathlib import Path
import sys
import tempfile
import time

from PIL import Image, ImageDraw, ImageFont

from harness import process, x11_display


def mono(size):
    try:
        return ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", size)
    except OSError:
        return ImageFont.load_default()


def make_remote_wallpaper(width=780, height=520):
    """Render a realistic workstation desktop on :91 for live session capture."""
    img = Image.new("RGB", (width, height), (20, 27, 42))
    draw = ImageDraw.Draw(img)
    for gx in range(0, width, 36):
        draw.line([(gx, 0), (gx, height)], fill=(28, 37, 56), width=1)
    for gy in range(0, height, 36):
        draw.line([(0, gy), (width, gy)], fill=(28, 37, 56), width=1)
    draw.rounded_rectangle(
        (36, 44, 520, 470), radius=10, fill=(16, 22, 35), outline=(62, 78, 108), width=2
    )
    draw.rectangle((38, 46, 518, 74), fill=(26, 35, 54))
    draw.ellipse((52, 55, 60, 63), fill=(239, 68, 68))
    draw.ellipse((68, 55, 76, 63), fill=(245, 158, 11))
    draw.ellipse((84, 55, 92, 63), fill=(34, 197, 94))
    font, small = mono(12), mono(11)
    draw.text(
        (108, 54),
        "studio-workstation: ~/raydesk/crates/desktop",
        fill=(210, 220, 236),
        font=small,
    )
    lines = [
        ("$ cargo test --workspace --locked", (96, 185, 252)),
        ("   Compiling raydesk-client v0.1.0", (166, 182, 206)),
        ("    Finished `test` profile in 0.38s", (94, 234, 212)),
        ("", (148, 163, 184)),
        ("fn decode_zero_copy(frame: &Captured) -> Result<()> {", (192, 148, 252)),
        ("    let target = pool.acquire_writable()?;", (244, 247, 252)),
        ("    decoder.decode_into(frame, target)?;", (244, 247, 252)),
        ("    Ok(())", (94, 234, 212)),
        ("}", (192, 148, 252)),
        ("", (148, 163, 184)),
        ("P50 input-to-photon: 4.82 ms @ 120 Hz", (252, 211, 77)),
    ]
    y = 92
    for text, color in lines:
        draw.text((56, y), text, fill=color, font=font)
        y += 24
    draw.rounded_rectangle(
        (544, 44, 744, 260), radius=10, fill=(22, 30, 48), outline=(58, 74, 104), width=2
    )
    draw.text((560, 62), "MEDIA PIPELINE", fill=(166, 182, 206), font=small)
    draw.text((560, 90), "H.264 4:2:0", fill=(244, 247, 252), font=font)
    draw.text((560, 116), "780 x 520  60 FPS", fill=(94, 234, 212), font=small)
    draw.rounded_rectangle((560, 150, 726, 164), radius=4, fill=(39, 51, 76))
    draw.rounded_rectangle((560, 150, 684, 164), radius=4, fill=(65, 108, 227))
    draw.text((560, 184), "Frame Budget: 1.2 ms", fill=(166, 182, 206), font=small)
    return img


def make_controller_backdrop(path, width=1280, height=800):
    """Create a calm architectural desktop wallpaper behind the Twilight Slate launcher."""
    img = Image.new("RGB", (width, height))
    draw = ImageDraw.Draw(img)
    for y in range(height):
        t = y / max(1, height - 1)
        r = int(31 * (1 - t) + 19 * t)
        g = int(39 * (1 - t) + 25 * t)
        b = int(58 * (1 - t) + 40 * t)
        draw.line([(0, y), (width, y)], fill=(r, g, b))
    for gx in range(0, width, 64):
        draw.line([(gx, 0), (gx, height)], fill=(38, 48, 70), width=1)
    draw.rectangle((0, 0, width, 24), fill=(24, 30, 44))
    small = mono(11)
    draw.text((16, 5), "Workstation Desktop  ·  1280×800", fill=(178, 193, 216), font=small)
    draw.text((width - 132, 5), "Wayland  ·  120Hz", fill=(154, 170, 198), font=small)
    img.save(path)


def make_host_desktop_backdrop(path, width=1280, height=800):
    """Create a host developer desktop backdrop for floating sharing and consent overlays."""
    img = Image.new("RGB", (width, height), (24, 31, 46))
    draw = ImageDraw.Draw(img)
    for y in range(height):
        t = y / max(1, height - 1)
        draw.line(
            [(0, y), (width, y)],
            fill=(
                int(30 * (1 - t) + 18 * t),
                int(38 * (1 - t) + 24 * t),
                int(56 * (1 - t) + 38 * t),
            ),
        )
    draw.rounded_rectangle(
        (44, 52, 820, 736), radius=12, fill=(19, 25, 39), outline=(56, 70, 96), width=2
    )
    draw.rectangle((46, 54, 818, 86), fill=(28, 36, 54))
    draw.ellipse((64, 65, 73, 74), fill=(239, 68, 68))
    draw.ellipse((80, 65, 89, 74), fill=(245, 158, 11))
    draw.ellipse((96, 65, 105, 74), fill=(34, 197, 94))
    font, small = mono(13), mono(11)
    draw.text(
        (124, 64), "local-workstation — nvim src/pipeline.rs", fill=(210, 220, 236), font=small
    )
    code_lines = [
        ("pub struct FramePipeline {", (192, 148, 252)),
        ("    encoder: HardwareEncoder,", (226, 232, 240)),
        ("    pacing: VideoBudget,", (226, 232, 240)),
        ("    target_fps: u32,", (226, 232, 240)),
        ("}", (192, 148, 252)),
        ("", (148, 163, 184)),
        ("impl FramePipeline {", (192, 148, 252)),
        ("    pub fn dispatch_next(&mut self, ts: Instant) -> Sample {", (96, 185, 252)),
        ("        self.encoder.submit_low_latency(ts)", (226, 232, 240)),
        ("    }", (96, 185, 252)),
        ("}", (192, 148, 252)),
    ]
    cy = 114
    for text, color in code_lines:
        draw.text((72, cy), text, fill=color, font=font)
        cy += 26
    img.save(path)


@contextmanager
def remote_x11_workstation(display_name=":91", width=780, height=520):
    script = f"""
from Xlib import X, display
d = display.Display("{display_name}")
s = d.screen()
w = s.root.create_window(0, 0, {width}, {height}, 0, s.root_depth, X.InputOutput, X.CopyFromParent,
                         event_mask=X.ExposureMask | X.KeyPressMask)
w.map()
gc = w.create_gc()
raw = open(r"{{RAW_PATH}}", "rb").read()
while True:
    e = d.next_event()
    if e.type == X.Expose and e.count == 0:
        stride = {width} * 4
        for ry in range(0, {height}, 32):
            rh = min(32, {height} - ry)
            chunk = raw[ry * stride:(ry + rh) * stride]
            w.put_image(gc, 0, ry, {width}, rh, X.ZPixmap, 24, 0, chunk)
        d.flush()
"""
    with tempfile.TemporaryDirectory() as td:
        img = make_remote_wallpaper(width, height)
        r, g, b = img.split()
        a = Image.new("L", img.size, 255)
        bgrx = Image.merge("RGBA", (b, g, r, a)).tobytes()
        raw_path = Path(td) / "wall.bgrx"
        raw_path.write_bytes(bgrx)
        py_file = Path(td) / "paint.py"
        py_file.write_text(script.replace("{RAW_PATH}", str(raw_path)))
        with x11_display(display_name, f"{width}x{height}x24"):
            with process(sys.executable, str(py_file)):
                time.sleep(0.35)
                yield
