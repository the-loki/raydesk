"""Verify GPUI Obsidian Precision Studio surfaces, zero-copy overlays, and Wayland LayerShell floating windows."""
from contextlib import contextmanager
from io import BytesIO
from pathlib import Path
import json
import os
import subprocess as sp
import sys
import tempfile
import time
from PIL import Image, ImageDraw, ImageFont
from browser import ART, BIN, expect, host, network, process, server, sync_playwright, wait_for

LIVE_DIR = ART / "gpui-live"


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


def make_remote_wallpaper(width=1040, height=676):
    """Render a crisp synthetic workstation desktop on :91 for realistic live session capture."""
    img = Image.new("RGB", (width, height), (15, 23, 42))
    draw = ImageDraw.Draw(img)
    # Subtle grid
    for gx in range(0, width, 40):
        draw.line([(gx, 0), (gx, height)], fill=(23, 33, 54), width=1)
    for gy in range(0, height, 40):
        draw.line([(0, gy), (width, gy)], fill=(23, 33, 54), width=1)
    # Simulated terminal / code editor window on remote workstation
    draw.rounded_rectangle((56, 48, 720, 560), radius=12, fill=(11, 16, 27), outline=(51, 65, 85), width=2)
    draw.rectangle((58, 50, 718, 84), fill=(22, 31, 48))
    draw.ellipse((74, 62, 84, 72), fill=(239, 68, 68))
    draw.ellipse((92, 62, 102, 72), fill=(245, 158, 11))
    draw.ellipse((110, 62, 120, 72), fill=(34, 197, 94))
    try:
        font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 14)
        small = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 12)
    except Exception:
        font = ImageFont.load_default()
        small = font
    draw.text((138, 59), "studio-workstation: ~/raydesk/crates/client", fill=(203, 213, 225), font=small)
    lines = [
        ("$ cargo test --workspace --locked", (56, 189, 248)),
        ("   Compiling raydesk-client v0.1.0", (148, 163, 184)),
        ("    Finished `test` profile in 0.42s", (34, 197, 94)),
        ("", (148, 163, 184)),
        ("fn decode_zero_copy(frame: &Captured) -> Result<()> {", (192, 132, 252)),
        ("    // Direct SHM & WlSubsurface presentation", (100, 116, 139)),
        ("    let target = pool.acquire_writable()?;", (248, 250, 252)),
        ("    decoder.decode_into(frame, target)?;", (248, 250, 252)),
        ("    Ok(())", (52, 211, 153)),
        ("}", (192, 132, 252)),
        ("", (148, 163, 184)),
        ("P50 input-to-photon: 5.24 ms @ 120 Hz", (250, 204, 21)),
    ]
    y = 104
    for text, color in lines:
        draw.text((80, y), text, fill=color, font=font)
        y += 28
    # Right status monitor card on remote desktop
    draw.rounded_rectangle((754, 48, 984, 300), radius=12, fill=(13, 20, 34), outline=(45, 60, 86), width=2)
    draw.text((774, 68), "GPU TELEMETRY", fill=(148, 163, 184), font=small)
    draw.text((774, 102), "H.264 4:2:0", fill=(248, 250, 252), font=font)
    draw.text((774, 134), "1040 x 676  60 FPS", fill=(34, 197, 94), font=small)
    draw.rounded_rectangle((774, 174, 964, 192), radius=5, fill=(30, 41, 59))
    draw.rounded_rectangle((774, 174, 912, 192), radius=5, fill=(37, 99, 235))
    draw.text((774, 212), "Frame Budget: 1.4 ms", fill=(148, 163, 184), font=small)
    return img


def make_host_desktop_backdrop(path, width=1280, height=820):
    """Create a realistic dark developer desktop wallpaper for the host floating-window showcase."""
    img = Image.new("RGB", (width, height), (18, 26, 41))
    draw = ImageDraw.Draw(img)
    for gx in range(0, width, 48):
        draw.line([(gx, 0), (gx, height)], fill=(25, 35, 54), width=1)
    for gy in range(0, height, 48):
        draw.line([(0, gy), (width, gy)], fill=(25, 35, 54), width=1)
    # Simulated local work window on the left of the host desktop so the top-right floating windows shine in context
    draw.rounded_rectangle((48, 54, 790, 740), radius=14, fill=(11, 16, 26), outline=(45, 58, 82), width=2)
    draw.rectangle((50, 56, 788, 92), fill=(20, 28, 44))
    draw.ellipse((68, 69, 78, 79), fill=(239, 68, 68))
    draw.ellipse((86, 69, 96, 79), fill=(245, 158, 11))
    draw.ellipse((104, 69, 114, 79), fill=(34, 197, 94))
    try:
        font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 14)
        small = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 12)
    except Exception:
        font = ImageFont.load_default()
        small = font
    draw.text((134, 67), "local-workstation — nvim src/pipeline.rs", fill=(203, 213, 225), font=small)
    code_lines = [
        ("pub struct FramePipeline {", (192, 132, 252)),
        ("    encoder: HardwareEncoder,", (226, 232, 240)),
        ("    pacing: VideoBudget,", (226, 232, 240)),
        ("    target_fps: u32,", (226, 232, 240)),
        ("}", (192, 132, 252)),
        ("", (148, 163, 184)),
        ("impl FramePipeline {", (192, 132, 252)),
        ("    pub fn dispatch_next(&mut self, ts: Instant) -> Sample {", (56, 189, 248)),
        ("        // Local host remains unobstructed while sharing pill floats top-right", (100, 116, 139)),
        ("        self.encoder.submit_low_latency(ts)", (226, 232, 240)),
        ("    }", (56, 189, 248)),
        ("}", (192, 132, 252)),
    ]
    cy = 120
    for text, color in code_lines:
        draw.text((78, cy), text, fill=color, font=font)
        cy += 28
    img.save(path)


@contextmanager
def remote_x11_workstation(display_name=":91", width=1040, height=676):
    script = f"""
import time
from Xlib import X, display
from PIL import Image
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
        # Convert RGB -> BGRX for 24-depth 32bpp X11 ZPixmap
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
def sway_desktop(work, outer_display, width=1160, height=780, bg_png=None, float_main=True):
    cfg = work / "sway.cfg"
    bg_rule = f"bg {bg_png} fill" if bg_png else "bg #162032 solid_color"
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

            # Second org + member bobby
            org2 = api_alice.post("/api/orgs", data={"name": "4K 渲染集群"}).json()["id"]
            inv = api_alice.post(f"/api/orgs/{org2}/invites", data={}).json()["code"]
            assert api_bobby.post("/api/join", data={"code": inv}).ok
            inv_main = api_alice.post("/api/orgs/1/invites", data={}).json()["code"]
            assert api_bobby.post("/api/join", data={"code": inv_main}).ok

            # Three machines in org 1: Idle Online, Busy Online, and Offline!
            code_idle = api_alice.post("/api/orgs/1/pairings", data={}).json()["code"]
            code_busy = api_alice.post("/api/orgs/1/pairings", data={}).json()["code"]
            code_off = api_alice.post("/api/orgs/1/pairings", data={}).json()["code"]
            assert api_alice.post("/api/pair", data={"name": "Archive Linux 备份机", "code": code_off}).ok

            # Prepare inbox files on the idle workstation
            inbox = work / "inbox"
            inbox.mkdir(exist_ok=True)
            (inbox / "架构规范说明.pdf").write_bytes(b"%PDF-1.7 sample" * 4096)
            (inbox / "benchmark-120hz.json").write_bytes(b'{"p50_ms": 5.24}\n' * 128)

            with remote_x11_workstation(":91", 1040, 676), remote_x11_workstation(":93", 800, 600):
                # Start idle host on :91 and busy host on :93
                prev_disp = os.environ["DISPLAY"]
                os.environ["DISPLAY"] = ":91"
                host_idle_cm = host(work, url, code_idle)
                host_idle = host_idle_cm.__enter__()
                busy_dir = work / "busy_host"
                busy_dir.mkdir()
                os.environ["DISPLAY"] = ":93"
                host_busy_cm = host(busy_dir, url, code_busy)
                host_busy = host_busy_cm.__enter__()
                os.environ["DISPLAY"] = prev_disp
                try:
                    # Rename devices cleanly via owner API: id 1 = Archive (offline), id 2 = Studio Workstation (idle), id 3 = 4K Render Node (busy)
                    me = api_alice.get("/api/me").json()
                    devs = me["orgs"][0]["devices"]
                    assert api_alice.post(f"/api/devices/{devs[1]['id']}", data={"name": "Studio Linux 工作站"}).ok
                    assert api_alice.post(f"/api/devices/{devs[2]['id']}", data={"name": "RTX 渲染节点"}).ok

                    # Occupy RTX 渲染节点 with a headless browser control session so Device.busy == True!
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

                    # Part 1: Controller UX & Live Session in Wayland Sway (1160x780, centered floating 1040x712 Raydesk window -> offset (+60, +34))
                    sway_work = work / "sway_ctrl"
                    sway_work.mkdir()
                    with sway_desktop(sway_work, outer_display, 1160, 780, float_main=True) as wl_env:
                        from Xlib.display import Display
                        xd = Display(outer_display)
                        sway_xwin = next(w.id for w in xd.screen().root.query_tree().children if w.get_geometry().width >= 1160)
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
                            # Window origin inside 1160x780 Sway output when 1040x712 is centered: (60, 34)
                            ox, oy = 60, 34
                            def click_win(wx, wy, pause=0.45):
                                xdo(outer_display, "mousemove", ox + wx, oy + wy, "click", 1)
                                time.sleep(pause)

                            time.sleep(2.0)
                            assert app.poll() is None
                            # Shot 01: Studio Auth Surface
                            xdo(outer_display, "type", "alice")
                            time.sleep(0.25)
                            grim(wl_env, LIVE_DIR / "01-gpui-auth.png")

                            # Complete login via Tab -> password -> Enter
                            xdo(outer_display, "key", "Tab")
                            xdo(outer_display, "type", "test-passphrase-long")
                            xdo(outer_display, "key", "Return")
                            time.sleep(1.1)

                            # Shot 02: Control Hub with Idle Online, Busy Occupied, and Offline machines!
                            grim(wl_env, LIVE_DIR / "02-gpui-hub-devices.png")

                            # Shot 03: Ctrl+K Command Palette
                            xdo(outer_display, "key", "ctrl+k")
                            time.sleep(0.35)
                            xdo(outer_display, "type", " Linux")
                            time.sleep(0.15)
                            xdo(outer_display, "key", "ctrl+a", "BackSpace")
                            time.sleep(0.25)
                            grim(wl_env, LIVE_DIR / "03-gpui-command-palette.png")
                            xdo(outer_display, "key", "Escape")
                            time.sleep(0.3)

                            # Shot 04: Non-destructive Guided Pairing Glass Modal over live Hub
                            click_win(958, 44, pause=0.6)
                            grim(wl_env, LIVE_DIR / "04-gpui-pairing-modal.png")
                            xdo(outer_display, "key", "Escape")
                            time.sleep(0.3)

                            # Shot 05: Organization Management view
                            click_win(118, 562, pause=0.5)
                            grim(wl_env, LIVE_DIR / "05-gpui-org-management.png")

                            # Return to My Devices & press Enter -> skips offline #1 and connects to idle #2 (Studio Linux 工作站)!
                            click_win(118, 520, pause=0.4)
                            xdo(outer_display, "key", "Return")
                            wait_for(lambda: "Wayland direct decode" in ctrl_log.read_text(), 12)
                            time.sleep(1.2)  # Wait for 1Hz Event::Stats telemetry to populate decoder/FPS/bitrate

                            # Shot 06: Active Live Control Session + Telemetry Diagnostics Popover
                            click_win(210, 18, pause=0.45)  # Click live telemetry chip in 36px stealth bar
                            grim(wl_env, LIVE_DIR / "06-gpui-session-telemetry.png")

                            # Close telemetry popover, open Special Keys popover, then open Non-Squeezing Floating File Drawer
                            click_win(210, 18, pause=0.25)
                            click_win(831, 18, pause=0.6)  # Click [文件] -> 340px floating drawer over live remote IDE
                            grim(wl_env, LIVE_DIR / "07-gpui-session-floating-drawer.png")

                            # Close drawer and verify Wayland zero-copy memfd mapping is active (3 buffers)
                            click_win(831, 18, pause=0.35)
                            wait_for(lambda: Path(f"/proc/{app.pid}/maps").read_text().count("/memfd:raydesk-video") == 3, 4)

                            # Disconnect back to Control Hub, then open Host Sharing Standby Card
                            xdo(outer_display, "key", "ctrl+alt+Escape")
                            time.sleep(0.5)

                    # Part 2: Host Sharing Standby Card + Two Frameless LayerShell Floating Windows ("Raydesk 共享" & "Raydesk 授权") over Desktop Wallpaper!
                    sway_host_dir = work / "sway_host"
                    sway_host_dir.mkdir()
                    backdrop_png = work / "host_backdrop.png"
                    make_host_desktop_backdrop(backdrop_png, 1280, 820)
                    with sway_desktop(sway_host_dir, outer_display, 1280, 820, bg_png=backdrop_png, float_main=True) as wl_host_env:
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
                            # Centered 1040x712 inside 1280x820 -> origin (120, 54)
                            hx, hy = 120, 54
                            def hclick(wx, wy, pause=0.4):
                                xdo(outer_display, "mousemove", hx + wx, hy + wy, "click", 1)
                                time.sleep(pause)

                            time.sleep(2.0)
                            assert host_app.poll() is None
                            # Switch to Host Sharing, enroll "Wayland Studio"
                            hclick(962, 28, pause=0.45)
                            xdo(outer_display, "type", "Wayland Studio")
                            xdo(outer_display, "key", "Tab")
                            xdo(outer_display, "type", "--delay", "2", "--", pair_code)
                            xdo(outer_display, "key", "Return")
                            wait_for(lambda: (host_home / ".config/raydesk/machine.json").exists(), 5)
                            time.sleep(0.5)

                            # Select 120 FPS & toggle Unattended ON to capture the amber security guardrail card!
                            hclick(660, 304, pause=0.3)
                            hclick(520, 364, pause=0.35)
                            # Shot 08: Standby Host Sharing Setup Card (120 FPS + Unattended amber guardrail)
                            grim(wl_host_env, LIVE_DIR / "08-gpui-sharing-standby.png")

                            # Toggle Unattended BACK OFF so incoming connection pops up "Raydesk 授权" Floating Consent Card!
                            hclick(520, 364, pause=0.25)
                            # Start sharing! Opens LayerShell "Raydesk 共享" (388x58) at TOP|RIGHT (16, 16)
                            hclick(520, 426, pause=0.6)

                            # Hide the main 1040x712 Raydesk window to Sway scratchpad so ONLY the frameless LayerShell floating windows hover over the desktop wallpaper!
                            sp.run(
                                ["swaymsg", '[title="^Raydesk$"]', "move", "scratchpad"],
                                env=wl_host_env,
                                check=True,
                            )
                            time.sleep(0.3)

                            # Initiate connection from Alice's browser -> triggers LayerShell "Raydesk 授权" (408x264) at TOP|RIGHT (86, 16)!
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

                            # Verify 1000ms anti-focus-steal Enter cooldown: pressing Return at ~350ms MUST NOT approve!
                            xdo(outer_display, "key", "Return")
                            time.sleep(0.2)
                            assert alice_page.locator("video").evaluate("v => v.videoWidth") == 0, "Enter during 1000ms cooldown must be ignored"

                            # Shot 09: Desktop Wallpaper + Frameless "Raydesk 共享" Mini-Pill + Frameless "Raydesk 授权" Incoming Consent Card!
                            grim(wl_host_env, LIVE_DIR / "09-gpui-floating-pill-and-consent.png")

                            # Approve by clicking [允许本次连接] on the top-right LayerShell "Raydesk 授权" card!
                            # On 1280x820 output: card is 408x264 at right=16, top=86 -> origin (1280-16-408, 86) = (856, 86)
                            # Approve button center inside card is (299, 225) -> screen (856+299, 86+225) = (1155, 311)
                            time.sleep(0.6)
                            xdo(outer_display, "mousemove", 1155, 311, "click", 1)
                            alice_page.wait_for_function("() => document.querySelector('video').videoWidth === 1280", timeout=10000)

                            # Upload a file from Alice's browser to trigger HostEvent::FileReceived banner expansion on "Raydesk 共享" pill!
                            alice_page.get_by_role("button", name="文件", exact=True).click()
                            alice_page.get_by_label("发送文件", exact=True).set_input_files({
                                "name": "设计交付清单.pdf",
                                "mimeType": "application/pdf",
                                "buffer": b"%PDF-1.7 live test" * 1024,
                            })
                            wait_for(lambda: (host_home / "Raydesk" / "设计交付清单.pdf").exists(), 6)
                            time.sleep(0.4)

                            # Shot 10: Active green "alice 正在控制本机" + expanded FileReceived notification banner on "Raydesk 共享" pill!
                            grim(wl_host_env, LIVE_DIR / "10-gpui-floating-pill-active-file.png")

                            # Click [停止共享] on "Raydesk 共享" pill (388x58/90 at right=16, top=16 -> origin (876, 16), stop button at ~(876+335, 16+25) = (1211, 41))
                            xdo(outer_display, "mousemove", 1211, 41, "click", 1)
                            expect(alice_page.locator("#session")).to_be_hidden(timeout=5000)

                    browser.close()
                    print("GPUI UX redesign E2E and all 10 live Wayland screenshots succeeded.")
                finally:
                    host_busy_cm.__exit__(None, None, None)
                    host_idle_cm.__exit__(None, None, None)


if __name__ == "__main__":
    main()
