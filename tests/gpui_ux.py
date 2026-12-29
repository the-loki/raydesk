"""Verify compact GPUI Porcelain Light & Graphite Dark surfaces, zero-copy overlays, and Wayland LayerShell floating windows."""
from contextlib import contextmanager
from io import BytesIO
from pathlib import Path
import os
import subprocess as sp
import sys
import tempfile
import time
from PIL import Image, ImageDraw, ImageFont
from browser import ART, BIN, expect, host, network, process, server, sync_playwright, wait_for

LIVE_DIR = ART / "gpui-v2"


def xdo(display, *args):
    return sp.check_output(
        ["xdotool", *map(str, args)],
        text=True,
        env={**os.environ, "DISPLAY": display},
        stderr=sp.DEVNULL,
    ).strip()


def grim(env, dest=None):
    raw = sp.check_output(["grim", "-t", "ppm", "-"], env=env)
    img = Image.open(BytesIO(raw))
    if dest is not None:
        dest.parent.mkdir(parents=True, exist_ok=True)
        img.save(dest)
    return img


def make_remote_wallpaper(width=780, height=494):
    """Render a crisp synthetic workstation desktop on :91 for realistic live session capture."""
    img = Image.new("RGB", (width, height), (14, 20, 34))
    draw = ImageDraw.Draw(img)
    for gx in range(0, width, 36):
        draw.line([(gx, 0), (gx, height)], fill=(21, 30, 48), width=1)
    for gy in range(0, height, 36):
        draw.line([(0, gy), (width, gy)], fill=(21, 30, 48), width=1)
    draw.rounded_rectangle((36, 30, 520, 444), radius=10, fill=(10, 14, 24), outline=(48, 62, 86), width=2)
    draw.rectangle((38, 32, 518, 60), fill=(19, 27, 42))
    draw.ellipse((52, 41, 60, 49), fill=(239, 68, 68))
    draw.ellipse((68, 41, 76, 49), fill=(245, 158, 11))
    draw.ellipse((84, 41, 92, 49), fill=(34, 197, 94))
    try:
        font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 12)
        small = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 11)
    except Exception:
        font = ImageFont.load_default()
        small = font
    draw.text((108, 40), "studio-workstation: ~/raydesk/crates/client", fill=(203, 213, 225), font=small)
    lines = [
        ("$ cargo test --workspace --locked", (56, 189, 248)),
        ("   Compiling raydesk-client v0.1.0", (148, 163, 184)),
        ("    Finished `test` profile in 0.38s", (34, 197, 94)),
        ("", (148, 163, 184)),
        ("fn decode_zero_copy(frame: &Captured) -> Result<()> {", (192, 132, 252)),
        ("    let target = pool.acquire_writable()?;", (248, 250, 252)),
        ("    decoder.decode_into(frame, target)?;", (248, 250, 252)),
        ("    Ok(())", (52, 211, 153)),
        ("}", (192, 132, 252)),
        ("", (148, 163, 184)),
        ("P50 input-to-photon: 4.82 ms @ 120 Hz", (250, 204, 21)),
    ]
    y = 78
    for text, color in lines:
        draw.text((56, y), text, fill=color, font=font)
        y += 24
    draw.rounded_rectangle((544, 30, 744, 244), radius=10, fill=(13, 19, 32), outline=(45, 60, 86), width=2)
    draw.text((560, 48), "MEDIA PIPELINE", fill=(148, 163, 184), font=small)
    draw.text((560, 76), "H.264 4:2:0", fill=(248, 250, 252), font=font)
    draw.text((560, 102), "780 x 494  60 FPS", fill=(34, 197, 94), font=small)
    draw.rounded_rectangle((560, 136, 726, 150), radius=4, fill=(30, 41, 59))
    draw.rounded_rectangle((560, 136, 684, 150), radius=4, fill=(37, 99, 235))
    draw.text((560, 170), "Frame Budget: 1.2 ms", fill=(148, 163, 184), font=small)
    return img


def make_controller_backdrop(path, width=1280, height=800):
    """Create a calm architectural slate desktop wallpaper that frames both Porcelain Light and Graphite Dark 780x520 windows."""
    img = Image.new("RGB", (width, height))
    draw = ImageDraw.Draw(img)
    for y in range(height):
        t = y / max(1, height - 1)
        r = int(56 * (1 - t) + 33 * t)
        g = int(72 * (1 - t) + 45 * t)
        b = int(98 * (1 - t) + 65 * t)
        draw.line([(0, y), (width, y)], fill=(r, g, b))
    for gx in range(0, width, 64):
        draw.line([(gx, 0), (gx, height)], fill=(62, 78, 104), width=1)
    # Subtle macOS-like top desktop menu bar for authentic scale reference
    draw.rectangle((0, 0, width, 24), fill=(24, 33, 48))
    try:
        small = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 11)
    except Exception:
        small = ImageFont.load_default()
    draw.text((16, 5), "Workstation Desktop  ·  1280×800", fill=(186, 198, 216), font=small)
    draw.text((width - 132, 5), "Wayland  ·  120Hz", fill=(148, 163, 184), font=small)
    img.save(path)


def make_host_desktop_backdrop(path, width=1280, height=800):
    """Create a realistic host developer desktop so the top-right 276x36 pill and 308x172 consent card shine in context."""
    img = Image.new("RGB", (width, height), (34, 46, 66))
    draw = ImageDraw.Draw(img)
    for y in range(height):
        t = y / max(1, height - 1)
        draw.line([(0, y), (width, y)], fill=(int(48 * (1 - t) + 28 * t), int(62 * (1 - t) + 38 * t), int(86 * (1 - t) + 56 * t)))
    draw.rounded_rectangle((44, 52, 820, 736), radius=12, fill=(15, 21, 33), outline=(56, 72, 98), width=2)
    draw.rectangle((46, 54, 818, 86), fill=(24, 33, 50))
    draw.ellipse((64, 65, 73, 74), fill=(239, 68, 68))
    draw.ellipse((80, 65, 89, 74), fill=(245, 158, 11))
    draw.ellipse((96, 65, 105, 74), fill=(34, 197, 94))
    try:
        font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 13)
        small = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 11)
    except Exception:
        font = ImageFont.load_default()
        small = font
    draw.text((124, 64), "local-workstation — nvim src/pipeline.rs", fill=(203, 213, 225), font=small)
    code_lines = [
        ("pub struct FramePipeline {", (192, 132, 252)),
        ("    encoder: HardwareEncoder,", (226, 232, 240)),
        ("    pacing: VideoBudget,", (226, 232, 240)),
        ("    target_fps: u32,", (226, 232, 240)),
        ("}", (192, 132, 252)),
        ("", (148, 163, 184)),
        ("impl FramePipeline {", (192, 132, 252)),
        ("    pub fn dispatch_next(&mut self, ts: Instant) -> Sample {", (56, 189, 248)),
        ("        self.encoder.submit_low_latency(ts)", (226, 232, 240)),
        ("    }", (56, 189, 248)),
        ("}", (192, 132, 252)),
    ]
    cy = 114
    for text, color in code_lines:
        draw.text((72, cy), text, fill=color, font=font)
        cy += 26
    img.save(path)


@contextmanager
def remote_x11_workstation(display_name=":91", width=780, height=494):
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
        with process("Xvfb", display_name, "-screen", "0", f"{width}x{height}x24", "-nolisten", "tcp"):
            wait_for(lambda: Path(f"/tmp/.X11-unix/X{display_name[1:]}").exists())
            with process(sys.executable, str(py_file)):
                time.sleep(0.35)
                yield


@contextmanager
def sway_desktop(work, outer_display, width=1280, height=800, bg_png=None, float_main=True):
    cfg = work / "sway.cfg"
    bg_rule = f"bg {bg_png} fill" if bg_png else "bg #223046 solid_color"
    float_rule = 'for_window [app_id="org.raydesk.Raydesk"] floating enable, move position center' if float_main else ""
    cfg.write_text(f"""xwayland disable
default_border none
default_floating_border none
output * mode {width}x{height} {bg_rule}
seat seat0 hide_cursor 0
focus_follows_mouse no
{float_rule}
""")
    env = {
        **os.environ,
        "DISPLAY": outer_display,
        "XDG_RUNTIME_DIR": str(work),
        "WLR_BACKENDS": "x11",
        "WLR_RENDERER": "pixman",
        "WLR_LIBINPUT_NO_DEVICES": "1",
    }
    env.pop("VK_ICD_FILENAMES", None)
    with process("sway", "--unsupported-gpu", "-c", str(cfg), env=env) as comp:
        def sock():
            assert comp.poll() is None
            return next((s.name for s in work.glob("wayland-*") if s.is_socket()), None)
        wl = wait_for(sock, 10)
        sway_sock = wait_for(lambda: next(work.glob("sway-ipc.*.sock"), None), 5)
        wl_env = {
            **os.environ,
            "XDG_RUNTIME_DIR": str(work),
            "WAYLAND_DISPLAY": wl,
            "SWAYSOCK": str(sway_sock),
            "XDG_SESSION_TYPE": "wayland",
            "XDG_CURRENT_DESKTOP": "sway",
        }
        wl_env.pop("DISPLAY", None)
        wl_env.pop("VK_ICD_FILENAMES", None)
        yield wl_env


def main():
    outer_display = os.environ["DISPLAY"]
    with tempfile.TemporaryDirectory() as tmp, sync_playwright() as pw:
        work = Path(tmp)
        with network(work) as ice, server(work, ice) as url:
            api_alice = pw.request.new_context(base_url=url)
            assert api_alice.post("/api/register", data={"name": "alice", "password": "test-passphrase-long"}).ok
            api_bobby = pw.request.new_context(base_url=url)
            assert api_bobby.post("/api/register", data={"name": "bobby", "password": "test-passphrase-long"}).ok

            org2 = api_alice.post("/api/orgs", data={"name": "4K 渲染集群"}).json()["id"]
            inv = api_alice.post(f"/api/orgs/{org2}/invites", data={}).json()["code"]
            assert api_bobby.post("/api/join", data={"code": inv}).ok
            inv_main = api_alice.post("/api/orgs/1/invites", data={}).json()["code"]
            assert api_bobby.post("/api/join", data={"code": inv_main}).ok

            code_idle = api_alice.post("/api/orgs/1/pairings", data={}).json()["code"]
            code_busy = api_alice.post("/api/orgs/1/pairings", data={}).json()["code"]
            code_off = api_alice.post("/api/orgs/1/pairings", data={}).json()["code"]
            assert api_alice.post("/api/pair", data={"name": "Archive Linux 备份机", "code": code_off}).ok

            inbox = work / "inbox"
            inbox.mkdir(exist_ok=True)
            (inbox / "架构规范说明.pdf").write_bytes(b"%PDF-1.7 sample" * 4096)
            (inbox / "benchmark-120hz.json").write_bytes(b'{"p50_ms": 4.82}\n' * 128)

            with remote_x11_workstation(":91", 780, 494), remote_x11_workstation(":93", 800, 600):
                prev_disp = os.environ["DISPLAY"]
                os.environ["DISPLAY"] = ":91"
                host_idle_cm = host(work, url, code_idle)
                host_idle_cm.__enter__()
                busy_dir = work / "busy_host"
                busy_dir.mkdir()
                os.environ["DISPLAY"] = ":93"
                host_busy_cm = host(busy_dir, url, code_busy)
                host_busy_cm.__enter__()
                os.environ["DISPLAY"] = prev_disp
                try:
                    me = api_alice.get("/api/me").json()
                    devs = me["orgs"][0]["devices"]
                    assert api_alice.post(f"/api/devices/{devs[1]['id']}", data={"name": "Studio Linux 工作站"}).ok
                    assert api_alice.post(f"/api/devices/{devs[2]['id']}", data={"name": "RTX 渲染节点"}).ok

                    browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
                    bobby_page = browser.new_page()
                    bobby_page.goto(url)
                    bobby_page.get_by_label("用户名", exact=True).fill("bobby")
                    bobby_page.get_by_label("密码", exact=True).fill("test-passphrase-long")
                    bobby_page.get_by_role("button", name="登录", exact=True).click()
                    rtx_card = bobby_page.locator("article.machine", has_text="RTX 渲染节点")
                    rtx_btn = rtx_card.get_by_role("button", name="连接", exact=True)
                    expect(rtx_btn).to_be_enabled(timeout=10000)
                    rtx_btn.click()
                    bobby_page.wait_for_function("() => document.querySelector('video').videoWidth === 800", timeout=10000)
                    wait_for(lambda: any(d["busy"] for d in api_alice.get("/api/me").json()["orgs"][0]["devices"]), 5)

                    # Part 1: Controller UX (780x520 centered on 1280x800 -> origin (250, 140))
                    sway_work = work / "sway_ctrl"
                    sway_work.mkdir()
                    ctrl_backdrop = work / "ctrl_backdrop.png"
                    make_controller_backdrop(ctrl_backdrop, 1280, 800)
                    with sway_desktop(sway_work, outer_display, 1280, 800, bg_png=ctrl_backdrop, float_main=True) as wl_env:
                        from Xlib.display import Display
                        xd = Display(outer_display)
                        sway_xwin = next(w.id for w in xd.screen().root.query_tree().children if w.get_geometry().width >= 1280)
                        xd.close()
                        xdo(outer_display, "windowfocus", "--sync", sway_xwin)

                        ctrl_home = work / "ctrl_home"
                        ctrl_home.mkdir()
                        ctrl_log = work / "ctrl.log"
                        with ctrl_log.open("w") as clog, process(
                            BIN / "raydesk",
                            env={**wl_env, "HOME": str(ctrl_home), "RAYDESK_SERVER": url, "RAYDESK_RENDER_LOG": "1"},
                            stderr=clog,
                        ) as app:
                            ox, oy = 250, 140
                            def click_win(wx, wy, pause=0.45):
                                xdo(outer_display, "mousemove", ox + wx, oy + wy, "click", 1)
                                time.sleep(pause)

                            time.sleep(2.0)
                            assert app.poll() is None
                            xdo(outer_display, "type", "alice")
                            time.sleep(0.25)
                            # Shot 01: Porcelain Light Auth
                            shot01 = grim(wl_env, LIVE_DIR / "01-gpui-light-auth.png")
                            bg_px = shot01.getpixel((ox + 60, oy + 260))[:3]
                            assert bg_px[0] > 235 and bg_px[1] > 235 and bg_px[2] > 235, f"Expected Porcelain Light default, got {bg_px}"

                            xdo(outer_display, "key", "Tab")
                            xdo(outer_display, "type", "test-passphrase-long")
                            xdo(outer_display, "key", "Return")
                            time.sleep(1.1)

                            # Shot 02: Porcelain Light Control Hub (52px icon rail + 42px hairline machine rows)
                            grim(wl_env, LIVE_DIR / "02-gpui-light-hub.png")

                            # Toggle to Parsec Graphite Dark via 52px rail Sun/Moon button (26, 397), capture Shot 11, and toggle back!
                            click_win(26, 397, pause=0.4)
                            shot11 = grim(wl_env, LIVE_DIR / "11-gpui-dark-hub.png")
                            dark_px = shot11.getpixel((ox + 400, oy + 420))[:3]
                            assert dark_px[0] < 35 and dark_px[1] < 35 and dark_px[2] < 40, f"Expected Graphite Dark toggle, got {dark_px}"
                            click_win(26, 397, pause=0.35)
                            restored_px = grim(wl_env).getpixel((ox + 400, oy + 420))[:3]
                            assert restored_px[0] > 235, f"Expected Porcelain Light restore, got {restored_px}"

                            # Shot 03: Ctrl+K Command Palette (420px wide, 28px rows)
                            xdo(outer_display, "key", "ctrl+k")
                            time.sleep(0.35)
                            grim(wl_env, LIVE_DIR / "03-gpui-light-palette.png")
                            xdo(outer_display, "key", "Escape")
                            time.sleep(0.3)

                            # Shot 04: Petite Pairing Code Modal (356px wide)
                            click_win(722, 31, pause=0.6)
                            grim(wl_env, LIVE_DIR / "04-gpui-light-pairing.png")
                            xdo(outer_display, "key", "Escape")
                            time.sleep(0.3)

                            # Shot 05: Organization Management view
                            click_win(26, 98, pause=0.45)
                            grim(wl_env, LIVE_DIR / "05-gpui-light-org.png")

                            # Return to My Devices & press Enter -> connects to idle Studio Linux 工作站
                            click_win(26, 60, pause=0.35)
                            xdo(outer_display, "key", "Return")
                            wait_for(lambda: "Wayland direct decode" in ctrl_log.read_text(), 12)
                            time.sleep(1.2)

                            # Shot 06: Active Session (26px featherweight strip + 228px Telemetry Popover)
                            click_win(190, 13, pause=0.45)
                            grim(wl_env, LIVE_DIR / "06-gpui-light-session-telemetry.png")

                            # Close telemetry popover, open 268px Floating File & Inbox Drawer
                            click_win(190, 13, pause=0.25)
                            click_win(630, 13, pause=0.6)
                            # Shot 07: Active Session + 268px Floating File Drawer
                            grim(wl_env, LIVE_DIR / "07-gpui-light-session-drawer.png")

                            # Close drawer and verify Wayland zero-copy 3x memfd buffers
                            click_win(630, 13, pause=0.35)
                            wait_for(lambda: Path(f"/proc/{app.pid}/maps").read_text().count("/memfd:raydesk-video") == 3, 4)

                            xdo(outer_display, "key", "ctrl+alt+Escape")
                            time.sleep(0.5)

                    # Part 2: Host Sharing (348px Standby Card + 276x36 "Raydesk 共享" + 308x172 "Raydesk 授权" in Light & Dark!)
                    sway_host_dir = work / "sway_host"
                    sway_host_dir.mkdir()
                    backdrop_png = work / "host_backdrop.png"
                    make_host_desktop_backdrop(backdrop_png, 1280, 800)
                    with sway_desktop(sway_host_dir, outer_display, 1280, 800, bg_png=backdrop_png, float_main=True) as wl_host_env:
                        from Xlib.display import Display
                        xd = Display(outer_display)
                        sway_xwin = next(w.id for w in xd.screen().root.query_tree().children if w.get_geometry().width >= 1280)
                        xd.close()
                        xdo(outer_display, "windowfocus", "--sync", sway_xwin)

                        host_home = work / "gpui_host_home"
                        host_home.mkdir()
                        pair_code = api_alice.post("/api/orgs/1/pairings", data={}).json()["code"]
                        with process(
                            BIN / "raydesk",
                            env={**wl_host_env, "HOME": str(host_home), "RAYDESK_SERVER": url},
                        ) as host_app:
                            # Centered 780x520 inside 1280x800 -> origin (250, 140)
                            hx, hy = 250, 140
                            def hclick(wx, wy, pause=0.4):
                                xdo(outer_display, "mousemove", hx + wx, hy + wy, "click", 1)
                                time.sleep(pause)

                            time.sleep(2.0)
                            assert host_app.poll() is None
                            # Open Host Sharing, enroll "Wayland Studio"
                            hclick(727, 16, pause=0.45)
                            xdo(outer_display, "type", "Wayland Studio")
                            xdo(outer_display, "key", "Tab")
                            xdo(outer_display, "type", "--delay", "2", "--", pair_code)
                            xdo(outer_display, "key", "Return")
                            wait_for(lambda: (host_home / ".config/raydesk/machine.json").exists(), 5)
                            time.sleep(0.5)

                            # Select 120 FPS & toggle Unattended ON for Shot 08
                            hclick(497, 171, pause=0.3)
                            hclick(390, 208, pause=0.35)
                            # Shot 08: Porcelain Light Host Sharing Standby Card (348px wide)
                            grim(wl_host_env, LIVE_DIR / "08-gpui-light-sharing-standby.png")

                            # Toggle Unattended OFF and click [开始本机共享] (390, 247)
                            hclick(390, 208, pause=0.25)
                            hclick(390, 247, pause=0.6)

                            # Hide main window to Sway scratchpad so ONLY LayerShell floating windows hover over desktop!
                            sp.run(["swaymsg", '[title="^Raydesk$"]', "move", "scratchpad"], env=wl_host_env, check=True)
                            time.sleep(0.3)

                            alice_page = browser.new_page()
                            alice_page.goto(url)
                            alice_page.get_by_label("用户名", exact=True).fill("alice")
                            alice_page.get_by_label("密码", exact=True).fill("test-passphrase-long")
                            alice_page.get_by_role("button", name="登录", exact=True).click()
                            target_card = alice_page.locator("article.machine", has_text="Wayland Studio")
                            target_connect = target_card.get_by_role("button", name="连接", exact=True)
                            expect(target_connect).to_be_enabled(timeout=10000)
                            target_connect.click()
                            time.sleep(0.35)

                            # Verify 1000ms anti-focus-steal Enter cooldown
                            xdo(outer_display, "key", "Return")
                            time.sleep(0.2)
                            assert alice_page.locator("video").evaluate("v => v.videoWidth") == 0, "Enter during 1000ms cooldown must be ignored"

                            # Shot 09: Porcelain Light "Raydesk 共享" (276x36) + "Raydesk 授权" (308x172) over desktop!
                            shot09 = grim(wl_host_env, LIVE_DIR / "09-gpui-light-floating-pill-consent.png")
                            # Consent card at (1280-12-308, 56) = (960, 56); sample background pixel (975, 72)
                            c_light = shot09.getpixel((975, 130))[:3]
                            assert c_light[0] > 215 and c_light[1] > 215, f"Expected Porcelain Light consent card, got {c_light}"

                            # Live Multi-Window Theme Sync verification: show main window, click [切换主题] (679, 16), hide main window -> both floating windows turn Dark!
                            sp.run(["swaymsg", "scratchpad", "show"], env=wl_host_env, check=True)
                            sp.run(["swaymsg", '[title="^Raydesk$"]', "move", "position", "center"], env=wl_host_env, check=True)
                            time.sleep(0.25)
                            # sharing-theme button in 32px top bar: right=12, back=74, gap=6, theme=24 -> x=[780-12-74-6-24..780-92]=[664..688], center (676, 16)
                            hclick(676, 16, pause=0.35)
                            sp.run(["swaymsg", '[title="^Raydesk$"]', "move", "scratchpad"], env=wl_host_env, check=True)
                            time.sleep(0.3)

                            # Shot 12: Parsec Graphite Dark "Raydesk 共享" + "Raydesk 授权" live-synced!
                            shot12 = grim(wl_host_env, LIVE_DIR / "12-gpui-dark-floating-pill-consent.png")
                            c_dark = shot12.getpixel((975, 130))[:3]
                            assert c_dark[0] < 45 and c_dark[1] < 45, f"Expected live-synced Graphite Dark consent card, got {c_dark}"

                            # Toggle back to Porcelain Light for Shot 10!
                            sp.run(["swaymsg", "scratchpad", "show"], env=wl_host_env, check=True)
                            sp.run(["swaymsg", '[title="^Raydesk$"]', "move", "position", "center"], env=wl_host_env, check=True)
                            time.sleep(0.25)
                            hclick(676, 16, pause=0.3)
                            sp.run(["swaymsg", '[title="^Raydesk$"]', "move", "scratchpad"], env=wl_host_env, check=True)
                            time.sleep(0.25)

                            # Approve connection by clicking [允许 Enter] on "Raydesk 授权" ((960+227, 56+147) = (1187, 203))
                            xdo(outer_display, "mousemove", 1187, 203, "click", 1)
                            alice_page.wait_for_function("() => document.querySelector('video').videoWidth === 1280", timeout=10000)

                            # Upload file from browser to trigger 276x58 FileReceived expansion on "Raydesk 共享"!
                            alice_page.get_by_role("button", name="文件", exact=True).click()
                            alice_page.get_by_label("发送文件", exact=True).set_input_files({
                                "name": "设计交付清单.pdf",
                                "mimeType": "application/pdf",
                                "buffer": b"%PDF-1.7 live test" * 1024,
                            })
                            wait_for(lambda: (host_home / "Raydesk" / "设计交付清单.pdf").exists(), 6)
                            time.sleep(0.4)

                            # Shot 10: Porcelain Light "Raydesk 共享" expanded (276x58) with active green "alice 控制中" & file toast!
                            grim(wl_host_env, LIVE_DIR / "10-gpui-light-floating-pill-file.png")

                            # Click [停止] on "Raydesk 共享" ((992+245, 12+18) = (1237, 30))
                            xdo(outer_display, "mousemove", 1237, 30, "click", 1)
                            expect(alice_page.locator("#session")).to_be_hidden(timeout=5000)

                    browser.close()
                    print("GPUI Parsec V2 Light/Dark E2E and all 12 live Wayland screenshots succeeded.")
                finally:
                    host_busy_cm.__exit__(None, None, None)
                    host_idle_cm.__exit__(None, None, None)


if __name__ == "__main__":
    main()
