"""Verify Parsec Obsidian Studio GPUI dark/light surfaces, zero-copy FAB overlays, and Wayland LayerShell floating windows."""
from contextlib import contextmanager
from pathlib import Path
import os
import subprocess as sp
import sys
import tempfile
import time

from PIL import Image, ImageDraw, ImageFont
from playwright.sync_api import expect, sync_playwright

from gpui_driver import (
    GpuiDriver,
    LAUNCHER_SIZE,
    auth_surface_probe_point,
    centered_origin,
    consent_surface_probe_point,
    hub_surface_probe_point,
    is_cloud_slate_light,
    is_obsidian_dark,
)
from harness import (
    ART,
    AccountClient,
    BIN,
    DEFAULT_PASSWORD,
    host,
    network,
    process,
    server,
    sway_compositor,
    wait_for,
    x11_display,
)

LIVE_DIR = Path(os.environ.get("RAYDESK_SHOT_DIR", str(ART / "gpui-v2")))
SWAY_SCREEN_SIZE = (1280, 800)


def make_remote_wallpaper(width=780, height=520):
    """Render a realistic dark workstation desktop on :91 for live session capture."""
    img = Image.new("RGB", (width, height), (12, 16, 28))
    draw = ImageDraw.Draw(img)
    for gx in range(0, width, 36):
        draw.line([(gx, 0), (gx, height)], fill=(19, 25, 42), width=1)
    for gy in range(0, height, 36):
        draw.line([(0, gy), (width, gy)], fill=(19, 25, 42), width=1)
    draw.rounded_rectangle(
        (36, 44, 520, 470), radius=10, fill=(10, 14, 24), outline=(48, 62, 86), width=2
    )
    draw.rectangle((38, 46, 518, 74), fill=(19, 27, 42))
    draw.ellipse((52, 55, 60, 63), fill=(239, 68, 68))
    draw.ellipse((68, 55, 76, 63), fill=(245, 158, 11))
    draw.ellipse((84, 55, 92, 63), fill=(34, 197, 94))
    try:
        font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 12)
        small = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 11)
    except Exception:
        font = ImageFont.load_default()
        small = font
    draw.text(
        (108, 54),
        "studio-workstation: ~/raydesk/crates/desktop",
        fill=(203, 213, 225),
        font=small,
    )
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
    y = 92
    for text, color in lines:
        draw.text((56, y), text, fill=color, font=font)
        y += 24
    draw.rounded_rectangle(
        (544, 44, 744, 260), radius=10, fill=(13, 19, 32), outline=(45, 60, 86), width=2
    )
    draw.text((560, 62), "MEDIA PIPELINE", fill=(148, 163, 184), font=small)
    draw.text((560, 90), "H.264 4:2:0", fill=(248, 250, 252), font=font)
    draw.text((560, 116), "780 x 520  60 FPS", fill=(34, 197, 94), font=small)
    draw.rounded_rectangle((560, 150, 726, 164), radius=4, fill=(30, 41, 59))
    draw.rounded_rectangle((560, 150, 684, 164), radius=4, fill=(67, 97, 238))
    draw.text((560, 184), "Frame Budget: 1.2 ms", fill=(148, 163, 184), font=small)
    return img


def make_controller_backdrop(path, width=1280, height=800):
    """Create a deep studio desktop wallpaper that frames both dark and light launcher windows."""
    img = Image.new("RGB", (width, height))
    draw = ImageDraw.Draw(img)
    for y in range(height):
        t = y / max(1, height - 1)
        r = int(26 * (1 - t) + 14 * t)
        g = int(34 * (1 - t) + 20 * t)
        b = int(52 * (1 - t) + 32 * t)
        draw.line([(0, y), (width, y)], fill=(r, g, b))
    for gx in range(0, width, 64):
        draw.line([(gx, 0), (gx, height)], fill=(30, 40, 60), width=1)
    draw.rectangle((0, 0, width, 24), fill=(11, 15, 24))
    try:
        small = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 11)
    except Exception:
        small = ImageFont.load_default()
    draw.text((16, 5), "Workstation Desktop  ·  1280×800", fill=(160, 174, 198), font=small)
    draw.text((width - 132, 5), "Wayland  ·  120Hz", fill=(125, 137, 161), font=small)
    img.save(path)


def make_host_desktop_backdrop(path, width=1280, height=800):
    """Create a host developer desktop backdrop for floating sharing and consent overlays."""
    img = Image.new("RGB", (width, height), (18, 24, 38))
    draw = ImageDraw.Draw(img)
    for y in range(height):
        t = y / max(1, height - 1)
        draw.line(
            [(0, y), (width, y)],
            fill=(
                int(24 * (1 - t) + 12 * t),
                int(32 * (1 - t) + 17 * t),
                int(48 * (1 - t) + 28 * t),
            ),
        )
    draw.rounded_rectangle(
        (44, 52, 820, 736), radius=12, fill=(11, 16, 26), outline=(44, 56, 78), width=2
    )
    draw.rectangle((46, 54, 818, 86), fill=(18, 25, 39))
    draw.ellipse((64, 65, 73, 74), fill=(239, 68, 68))
    draw.ellipse((80, 65, 89, 74), fill=(245, 158, 11))
    draw.ellipse((96, 65, 105, 74), fill=(34, 197, 94))
    try:
        font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 13)
        small = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 11)
    except Exception:
        font = ImageFont.load_default()
        small = font
    draw.text(
        (124, 64), "local-workstation — nvim src/pipeline.rs", fill=(203, 213, 225), font=small
    )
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


def web_upload_file(page, file_payload):
    files_btn = page.get_by_role("button", name="文件", exact=True)
    if files_btn.count() and files_btn.first.is_visible():
        files_btn.first.click()
    else:
        page.get_by_role("button", name="会话菜单", exact=True).click()
    page.get_by_label("发送文件", exact=True).set_input_files(file_payload)


def main():
    outer_display = os.environ["DISPLAY"]
    screen_w, screen_h = SWAY_SCREEN_SIZE
    win_origin = centered_origin(screen_w, screen_h)
    with tempfile.TemporaryDirectory() as tmp, sync_playwright() as pw:
        work = Path(tmp)
        with network(work) as ice, server(work, ice) as url:
            alice = AccountClient.register(url, "alice")
            bobby = AccountClient.register(url, "bobby")

            org2 = alice.create_org("4K 渲染集群")
            bobby.join_org(alice.issue_invite(org2))
            bobby.join_org(alice.issue_invite(1))

            code_idle = alice.issue_pairing(1)
            code_busy = alice.issue_pairing(1)
            code_off = alice.issue_pairing(1)
            alice.pair_device(code_off, name="Archive Linux 备份机")

            inbox = work / "inbox"
            inbox.mkdir(exist_ok=True)
            (inbox / "架构规范说明.pdf").write_bytes(b"%PDF-1.7 sample" * 4096)
            (inbox / "benchmark-120hz.json").write_bytes(b'{"p50_ms": 4.82}\n' * 128)

            with remote_x11_workstation(":91", 780, 520), remote_x11_workstation(":93", 800, 600):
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
                    devs = alice.orgs()[0]["devices"]
                    alice.rename_device(devs[1]["id"], "Studio Linux 工作站")
                    alice.rename_device(devs[2]["id"], "RTX 渲染节点")

                    browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
                    bobby_page = browser.new_page()
                    bobby_page.goto(url)
                    bobby_page.get_by_label("用户名", exact=True).fill("bobby")
                    bobby_page.get_by_label("密码", exact=True).fill(DEFAULT_PASSWORD)
                    bobby_page.get_by_role("button", name="登录", exact=True).click()
                    rtx_card = bobby_page.locator("article.machine", has_text="RTX 渲染节点")
                    rtx_btn = rtx_card.get_by_role("button", name="连接", exact=True)
                    expect(rtx_btn).to_be_enabled(timeout=10000)
                    rtx_btn.click()
                    bobby_page.wait_for_function(
                        "() => document.querySelector('video').videoWidth === 800", timeout=10000
                    )
                    wait_for(lambda: any(d["busy"] for d in alice.orgs()[0]["devices"]), 5)

                    # Part 1: Controller UX inside nested Wayland compositor
                    sway_work = work / "sway_ctrl"
                    sway_work.mkdir()
                    ctrl_backdrop = work / "ctrl_backdrop.png"
                    make_controller_backdrop(ctrl_backdrop, screen_w, screen_h)
                    with sway_compositor(
                        sway_work,
                        outer_display,
                        screen_w,
                        screen_h,
                        bg_png=ctrl_backdrop,
                        float_main=True,
                    ) as wl_env:
                        ctrl = GpuiDriver(
                            display=outer_display,
                            origin=win_origin,
                            size=LAUNCHER_SIZE,
                            wayland_env=wl_env,
                        )
                        ctrl.wait_main_window(compositor_min_width=screen_w)

                        ctrl_home = work / "ctrl_home"
                        ctrl_home.mkdir()
                        ctrl_log = work / "ctrl.log"
                        with ctrl_log.open("w") as clog, process(
                            BIN / "raydesk",
                            env={
                                **wl_env,
                                "HOME": str(ctrl_home),
                                "RAYDESK_SERVER": url,
                                "RAYDESK_RENDER_LOG": "1",
                            },
                            stderr=clog,
                        ) as app:
                            time.sleep(2.0)
                            assert app.poll() is None
                            ctrl.xdo("type", "alice")
                            time.sleep(0.25)
                            ctrl.capture(LIVE_DIR / "01-gpui-auth.png")
                            bg_px = ctrl.window_pixel(*auth_surface_probe_point())
                            assert is_obsidian_dark(
                                bg_px
                            ), f"Expected Obsidian Studio dark auth surface, got {bg_px}"

                            ctrl.xdo("key", "Tab")
                            ctrl.xdo("type", DEFAULT_PASSWORD)
                            ctrl.xdo("key", "Return")
                            time.sleep(1.1)

                            ctrl.capture(LIVE_DIR / "02-gpui-hub-dark.png")
                            hub_dark = ctrl.window_pixel(*hub_surface_probe_point())
                            assert is_obsidian_dark(
                                hub_dark
                            ), f"Expected Obsidian Studio dark hub surface, got {hub_dark}"

                            ctrl.switch_rail_tab("theme", pause=0.4)
                            ctrl.capture(LIVE_DIR / "03-gpui-hub-light.png")
                            light_px = ctrl.window_pixel(*hub_surface_probe_point())
                            assert is_cloud_slate_light(
                                light_px
                            ), f"Expected Cloud Slate light hub surface after toggle, got {light_px}"
                            ctrl.switch_rail_tab("theme", pause=0.35)
                            restored_px = ctrl.window_pixel(*hub_surface_probe_point())
                            assert is_obsidian_dark(
                                restored_px
                            ), f"Expected Obsidian dark hub restore, got {restored_px}"

                            ctrl.xdo("key", "ctrl+k")
                            time.sleep(0.35)
                            ctrl.capture(LIVE_DIR / "04-gpui-palette.png")
                            ctrl.xdo("key", "Escape")
                            time.sleep(0.3)

                            ctrl.click_add_device(pause=0.6)
                            ctrl.capture(LIVE_DIR / "05-gpui-pairing.png")
                            ctrl.xdo("key", "Escape")
                            time.sleep(0.3)

                            ctrl.switch_rail_tab("org", pause=0.45)
                            ctrl.capture(LIVE_DIR / "06-gpui-org.png")

                            ctrl.switch_rail_tab("devices", pause=0.35)
                            ctrl.connect_first_keyboard()
                            wait_for(lambda: "Wayland direct decode" in ctrl_log.read_text(), 12)
                            time.sleep(1.2)
                            wait_for(
                                lambda: Path(f"/proc/{app.pid}/maps")
                                .read_text()
                                .count("/memfd:raydesk-video")
                                == 3,
                                4,
                            )

                            # Clean zero-chrome session with Parsec Perf Bar toggled ON
                            ctrl.toggle_perf_bar(pause=0.45)
                            ctrl.capture(LIVE_DIR / "07-gpui-session-clean-perf.png")

                            # Open 34x34 FAB Popover Menu + expand hug-content inline Inbox
                            ctrl.open_session_inbox(pause=0.6)
                            ctrl.capture(LIVE_DIR / "08-gpui-session-menu-inbox.png")

                            # Dismiss menu + perf bar -> verify zero-copy 3 video memfds restore
                            ctrl.close_session_menu(pause=0.25)
                            ctrl.toggle_perf_bar(pause=0.35)
                            wait_for(
                                lambda: Path(f"/proc/{app.pid}/maps")
                                .read_text()
                                .count("/memfd:raydesk-video")
                                == 3,
                                4,
                            )

                            ctrl.disconnect_shortcut()
                            time.sleep(0.5)

                    # Part 2: Host sharing 2-panel studio & Wayland LayerShell floating overlays
                    sway_host_dir = work / "sway_host"
                    sway_host_dir.mkdir()
                    backdrop_png = work / "host_backdrop.png"
                    make_host_desktop_backdrop(backdrop_png, screen_w, screen_h)
                    with sway_compositor(
                        sway_host_dir,
                        outer_display,
                        screen_w,
                        screen_h,
                        bg_png=backdrop_png,
                        float_main=True,
                    ) as wl_host_env:
                        hdrv = GpuiDriver(
                            display=outer_display,
                            origin=win_origin,
                            size=LAUNCHER_SIZE,
                            wayland_env=wl_host_env,
                        )
                        hdrv.wait_main_window(compositor_min_width=screen_w)

                        host_home = work / "gpui_host_home"
                        host_home.mkdir()
                        pair_code = alice.issue_pairing(1)
                        with process(
                            BIN / "raydesk",
                            env={**wl_host_env, "HOME": str(host_home), "RAYDESK_SERVER": url},
                        ) as host_app:
                            time.sleep(2.0)
                            assert host_app.poll() is None
                            hdrv.login_keyboard("alice", DEFAULT_PASSWORD, settle=1.0)
                            hdrv.switch_rail_tab("sharing", pause=0.45)
                            hdrv.enroll_local_host("Wayland Studio", pair_code, delay_ms=2, pause=0)
                            wait_for(
                                lambda: (host_home / ".config/raydesk/machine.json").exists(), 5
                            )
                            time.sleep(0.5)

                            hdrv.select_sharing_fps(120, pause=0.3, has_rail=True)
                            hdrv.toggle_unattended(pause=0.35, has_rail=True)
                            hdrv.capture(LIVE_DIR / "09-gpui-sharing-standby.png")

                            hdrv.toggle_unattended(pause=0.25, has_rail=True)
                            hdrv.start_host_sharing(via_click=True, pause=0.6, has_rail=True)

                            alice_page = browser.new_page()
                            alice_page.goto(url)
                            alice_page.get_by_label("用户名", exact=True).fill("alice")
                            alice_page.get_by_label("密码", exact=True).fill(DEFAULT_PASSWORD)
                            alice_page.get_by_role("button", name="登录", exact=True).click()
                            target_card = alice_page.locator(
                                "article.machine", has_text="Wayland Studio"
                            )
                            target_connect = target_card.get_by_role(
                                "button", name="连接", exact=True
                            )
                            expect(target_connect).to_be_enabled(timeout=10000)
                            target_connect.click()
                            time.sleep(0.35)

                            # Verify initial anti-focus-steal Enter cooldown
                            hdrv.xdo("key", "Return")
                            time.sleep(0.2)
                            assert (
                                alice_page.locator("video").evaluate("v => v.videoWidth") == 0
                            ), "Enter during initial cooldown must be ignored"

                            # Capture main live console + floating top-right pill + bottom-right consent card together!
                            shot_live = hdrv.capture(
                                LIVE_DIR / "10-gpui-live-pill-consent.png"
                            )
                            consent_probe = consent_surface_probe_point(
                                screen_width=screen_w, screen_height=screen_h
                            )
                            c_dark = shot_live.getpixel(consent_probe)[:3]
                            assert is_obsidian_dark(
                                c_dark
                            ), f"Expected Obsidian dark consent card, got {c_dark}"

                            # Toggle light theme on main window via left rail and verify floating consent card live-syncs
                            hdrv.switch_rail_tab("theme", pause=0.4)
                            shot_light = hdrv.capture(
                                LIVE_DIR / "11-gpui-light-pill-consent.png"
                            )
                            c_light = shot_light.getpixel(consent_probe)[:3]
                            assert is_cloud_slate_light(
                                c_light
                            ), f"Expected live-synced Cloud Slate light consent card, got {c_light}"

                            # Toggle back to Obsidian dark
                            hdrv.switch_rail_tab("theme", pause=0.3)

                            hdrv.approve_consent(
                                screen_width=screen_w, screen_height=screen_h
                            )
                            alice_page.wait_for_function(
                                f"() => document.querySelector('video').videoWidth === {screen_w}",
                                timeout=10000,
                            )

                            web_upload_file(
                                alice_page,
                                {
                                    "name": "设计交付清单.pdf",
                                    "mimeType": "application/pdf",
                                    "buffer": b"%PDF-1.7 live test" * 1024,
                                },
                            )
                            wait_for(
                                lambda: (host_home / "Raydesk" / "设计交付清单.pdf").exists(), 6
                            )
                            time.sleep(0.4)

                            hdrv.capture(LIVE_DIR / "12-gpui-pill-file-toast.png")

                            hdrv.stop_sharing_pill(screen_width=screen_w)
                            expect(alice_page.locator("#session")).to_be_hidden(timeout=5000)

                    browser.close()
                    print("Parsec Obsidian Studio GPUI surfaces and all 12 live Wayland screenshots succeeded.")
                finally:
                    host_busy_cm.__exit__(None, None, None)
                    host_idle_cm.__exit__(None, None, None)


if __name__ == "__main__":
    main()
