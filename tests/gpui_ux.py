"""Verify Raydesk's desktop windows in a live Wayland session: sign-in, hub, session menu, sharing and consent."""
from contextlib import contextmanager
from pathlib import Path
import os
import tempfile
import time

from playwright.sync_api import expect, sync_playwright

from gpui_driver import GpuiDriver
from gpui_geometry import (
    LAUNCHER_SIZE,
    auth_surface_probe_point,
    centered_origin,
    compute_overlay_layout,
    consent_surface_probe_point,
    hub_surface_probe_point,
)
from gpui_probes import is_twilight_slate
from gpui_scenery import (
    make_controller_backdrop,
    make_host_desktop_backdrop,
    remote_x11_workstation,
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
)

LIVE_DIR = Path(os.environ.get("RAYDESK_SHOT_DIR", str(ART / "gpui-twilight")))
SCREEN_SIZE = (1280, 800)


def web_upload_file(page, file_payload):
    menu_btn = page.get_by_role("button", name="会话菜单", exact=True)
    if menu_btn.count() and menu_btn.first.is_visible():
        menu_btn.first.click()
        files_row = page.locator("#menu-files")
        if files_row.count() and files_row.first.is_visible():
            files_row.first.click()
    else:
        files_btn = page.get_by_role("button", name="文件", exact=True)
        if files_btn.count() and files_btn.first.is_visible():
            files_btn.first.click()
    page.get_by_label("发送文件", exact=True).set_input_files(file_payload)


def web_sign_in(browser, url, user):
    page = browser.new_page()
    page.goto(url)
    page.get_by_label("用户名", exact=True).fill(user)
    page.get_by_label("密码", exact=True).fill(DEFAULT_PASSWORD)
    page.get_by_role("button", name="登录", exact=True).click()
    return page


def shared_video_buffers(pid):
    """How many pictures the compositor reads straight from the decoder's memory."""
    return Path(f"/proc/{pid}/maps").read_text().count("/memfd:raydesk-video")


@contextmanager
def desktop_session(work, backdrop):
    """A nested Wayland desktop with a Raydesk window in its middle, and the driver for it."""
    work.mkdir()
    outer_display = os.environ["DISPLAY"]
    with sway_compositor(
        work, outer_display, *SCREEN_SIZE, bg_png=backdrop, float_main=True
    ) as wl_env:
        drv = GpuiDriver(
            display=outer_display,
            origin=centered_origin(*SCREEN_SIZE),
            size=LAUNCHER_SIZE,
            wayland_env=wl_env,
        )
        drv.wait_main_window(compositor_min_width=SCREEN_SIZE[0])
        yield drv


@contextmanager
def host_on(display, work, url, code):
    """A shared machine that captures the given X11 display."""
    work.mkdir(exist_ok=True)
    with host(work, url, code, env={"DISPLAY": display}) as service:
        yield service


def check_controller(work, url):
    """Sign in, open a session, drag the menu button and walk through the menu."""
    home = work / "ctrl_home"
    home.mkdir()
    backdrop = work / "ctrl_backdrop.png"
    make_controller_backdrop(backdrop, *SCREEN_SIZE)
    ctrl_log = work / "ctrl.log"
    with desktop_session(work / "sway_ctrl", backdrop) as ctrl, ctrl_log.open("w") as clog:
        with process(
            BIN / "raydesk",
            env={
                **ctrl.wayland_env,
                "HOME": str(home),
                "RAYDESK_SERVER": url,
                "RAYDESK_RENDER_LOG": "1",
            },
            stderr=clog,
        ) as app:
            wait_for(ctrl.is_signed_out, 15)
            assert app.poll() is None
            ctrl.xdo("type", "alice")
            time.sleep(0.25)
            ctrl.capture(LIVE_DIR / "01-gpui-auth-twilight.png")
            bg_px = ctrl.window_pixel(*auth_surface_probe_point())
            assert is_twilight_slate(
                bg_px
            ), f"Expected Twilight Slate auth surface, got {bg_px}"

            ctrl.xdo("key", "Tab")
            ctrl.xdo("type", DEFAULT_PASSWORD)
            ctrl.xdo("key", "Return")
            wait_for(ctrl.is_signed_in, 15)

            ctrl.capture(LIVE_DIR / "02-gpui-hub-twilight.png")
            hub_px = ctrl.window_pixel(*hub_surface_probe_point())
            assert is_twilight_slate(
                hub_px
            ), f"Expected Twilight Slate hub surface, got {hub_px}"

            ctrl.switch_rail_tab("org", pause=0.45)
            ctrl.capture(LIVE_DIR / "03-gpui-org-twilight.png")

            ctrl.switch_rail_tab("devices", pause=0.35)
            ctrl.connect_first_keyboard()
            wait_for(lambda: "Wayland direct decode" in ctrl_log.read_text(), 12)
            time.sleep(1.2)
            wait_for(lambda: shared_video_buffers(app.pid) == 3, 4)

            # Free-form arbitrary drag of floating logo to (520, 56), verify zero-copy resumes.
            dragged = ctrl.drag_session_fab(520, 56, pause=0.35)
            assert dragged == (520, 56), dragged
            wait_for(lambda: shared_video_buffers(app.pid) == 3, 4)

            # Toggle top perf bar ON and open ONLY the compact 188px Parsec popup menu.
            ctrl.toggle_perf_bar(pause=0.35)
            ctrl.toggle_session_menu(pause=0.45)
            ctrl.capture(LIVE_DIR / "06-gpui-session-menu-only.png")
            assert ctrl.menu_overlay_is_visible(), "Expected Twilight Slate compact menu"
            layout = compute_overlay_layout(dragged, LAUNCHER_SIZE, "files")
            px, py = layout["popover"]
            # Verify no big inbox/keys panel is open before explicitly clicking a submenu.
            before_pop = ctrl.window_pixel(px + 120, py + 70)
            assert not is_twilight_slate(
                before_pop
            ), f"Popover area should show remote video before click, got {before_pop}"

            # Explicitly click "文件与收件箱 ▸": on-demand popover opens to the left of menu!
            ctrl.click_session_menu("files", pause=0.6)
            ctrl.capture(LIVE_DIR / "07-gpui-session-inbox-popover.png")
            after_pop = ctrl.window_pixel(px + 120, py + 20)
            assert is_twilight_slate(
                after_pop
            ), f"Expected Twilight Slate files popover after click, got {after_pop}"

            # Stepped Esc: 1st Esc closes popover ONLY (menu stays open); 2nd Esc closes menu.
            ctrl.close_session_popover(pause=0.3)
            assert ctrl.menu_overlay_is_visible(), "1st Esc should keep compact menu open"
            cleared_pop = ctrl.window_pixel(px + 120, py + 20)
            assert not is_twilight_slate(
                cleared_pop
            ), f"1st Esc should close files popover, got {cleared_pop}"
            ctrl.close_session_menu(pause=0.25)
            ctrl.toggle_perf_bar(pause=0.35)
            wait_for(lambda: shared_video_buffers(app.pid) == 3, 4)

            ctrl.disconnect_shortcut()
            time.sleep(0.5)


def check_host_sharing(work, url, alice, browser):
    """Pair this machine, share it, answer the consent card and stop from the pill."""
    screen_w, screen_h = SCREEN_SIZE
    host_home = work / "gpui_host_home"
    host_home.mkdir()
    backdrop = work / "host_backdrop.png"
    make_host_desktop_backdrop(backdrop, *SCREEN_SIZE)
    with desktop_session(work / "sway_host", backdrop) as hdrv:
        pair_code = alice.issue_pairing(1)
        with process(
            BIN / "raydesk",
            env={**hdrv.wayland_env, "HOME": str(host_home), "RAYDESK_SERVER": url},
        ) as host_app:
            wait_for(hdrv.is_signed_out, 15)
            assert host_app.poll() is None
            hdrv.login_keyboard()
            wait_for(hdrv.is_signed_in, 15)
            hdrv.switch_rail_tab("sharing", pause=0.45)
            hdrv.enroll_local_host("Wayland Studio", pair_code, delay_ms=2, pause=0)
            wait_for((host_home / ".config/raydesk/machine.json").exists, 15)
            time.sleep(0.5)

            hdrv.select_sharing_fps(120, pause=0.3, has_rail=True)
            hdrv.toggle_unattended(pause=0.35, has_rail=True)
            hdrv.capture(LIVE_DIR / "04-gpui-sharing-standby.png")

            hdrv.toggle_unattended(pause=0.25, has_rail=True)
            hdrv.start_host_sharing(via_click=True, pause=0.6, has_rail=True)

            alice_page = web_sign_in(browser, url, "alice")
            target_card = alice_page.locator(
                "article.machine", has_text="Wayland Studio"
            )
            target_connect = target_card.get_by_role(
                "button", name="连接", exact=True
            )
            expect(target_connect).to_be_enabled(timeout=10000)
            target_connect.click()
            time.sleep(0.35)

            # Verify initial anti-focus-steal Enter cooldown.
            hdrv.xdo("key", "Return")
            time.sleep(0.2)
            assert (
                alice_page.locator("video").evaluate("v => v.videoWidth") == 0
            ), "Enter during initial cooldown must be ignored"

            # Capture main live console + top-right pill + bottom-right consent card together.
            shot_live = hdrv.capture(
                LIVE_DIR / "05-gpui-live-pill-consent.png"
            )
            consent_probe = consent_surface_probe_point(
                screen_width=screen_w, screen_height=screen_h
            )
            c_px = shot_live.getpixel(consent_probe)[:3]
            assert is_twilight_slate(
                c_px
            ), f"Expected Twilight Slate consent card, got {c_px}"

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

            hdrv.stop_sharing_pill(screen_width=screen_w)
            expect(alice_page.locator("#session")).to_be_hidden(timeout=5000)


def main():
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
                with host_on(":91", work, url, code_idle), host_on(
                    ":93", work / "busy_host", url, code_busy
                ):
                    devs = alice.orgs()[0]["devices"]
                    alice.rename_device(devs[1]["id"], "Studio Linux 工作站")
                    alice.rename_device(devs[2]["id"], "RTX 渲染节点")

                    browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
                    bobby_page = web_sign_in(browser, url, "bobby")
                    rtx_card = bobby_page.locator("article.machine", has_text="RTX 渲染节点")
                    rtx_btn = rtx_card.get_by_role("button", name="连接", exact=True)
                    expect(rtx_btn).to_be_enabled(timeout=10000)
                    rtx_btn.click()
                    bobby_page.wait_for_function(
                        "() => document.querySelector('video').videoWidth === 800", timeout=10000
                    )
                    wait_for(lambda: any(d["busy"] for d in alice.orgs()[0]["devices"]), 5)

                    check_controller(work, url)
                    check_host_sharing(work, url, alice, browser)
                    browser.close()
    print("Desktop windows, session menu, host sharing and all 7 live Wayland screenshots passed.")


if __name__ == "__main__":
    main()
