"""Verify Raydesk's desktop windows in a live Wayland session: sign-in, hub, session menu and sharing."""
from contextlib import contextmanager
from pathlib import Path
import os
import signal
import tempfile
import time

from PIL import Image
from playwright.sync_api import expect, sync_playwright

from browser_page import connect, sign_in
from gpui_driver import GpuiDriver
from gpui_geometry import LAUNCHER_SIZE, centered_origin, title_point
from gpui_probes import is_hub_background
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
    random_password,
    server,
    sway_compositor,
    wait_for,
)

LIVE_DIR = Path(os.environ.get("RAYDESK_SHOT_DIR", str(ART / "gpui")))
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
    page.get_by_label("发送文件…", exact=True).set_input_files(file_payload)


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
        drv.offers_screen = False
        drv.wait_main_window(compositor_min_width=SCREEN_SIZE[0])
        yield drv


@contextmanager
def host_on(display, work, url, code, name):
    """A shared machine that captures the given X11 display: its log and its process."""
    work.mkdir(exist_ok=True)
    log = work / "host.log"
    with log.open("w") as out:
        with host(work, url, code, log=out, env={"DISPLAY": display}, name=name) as machine:
            yield log, machine


def check_frame(drv, app, backdrop, machine):
    """The window draws its frame itself: small corners, edges that resize it, and its own buttons."""
    with Image.open(backdrop) as picture:
        behind = picture.convert("RGB")
    width, height = drv.size
    ox, oy = drv.origin
    for x, y in ((0, 0), (width - 1, 0), (0, height - 1), (width - 1, height - 1)):
        shown, wanted = drv.window_pixel(x, y), behind.getpixel((ox + x, oy + y))
        assert max(abs(a - b) for a, b in zip(shown, wanted)) < 40, f"A square corner at {x}, {y}: {shown}"
    assert drv.has_own_frame()

    def drag(start, by):
        drv.move_point(start[0] - 4, start[1] - 4)
        time.sleep(0.1)
        drv.move_point(*start)
        time.sleep(0.1)
        drv.xdo("mousedown", 1)
        for part in (0.5, 1):
            time.sleep(0.15)
            drv.move_point(start[0] + by[0] * part, start[1] + by[1] * part)
        time.sleep(0.15)
        drv.xdo("mouseup", 1)

    in_window = lambda x, y: is_hub_background(drv.window_pixel(x, y))
    drag((width - 2, 200), (60, 0))
    wait_for(lambda: in_window(width + 55, 200), 4)
    drv.size = (width + 60, height)
    drag(title_point("move", drv.size[0]), (-80, 40))
    wait_for(lambda: not in_window(8, 2) and in_window(-72, 300), 4)
    drv.origin = ox, oy = ox - 80, oy + 40
    drv.capture(LIVE_DIR / "10-moved.png")

    # The same holds while the other computer does not answer.
    machine.send_signal(signal.SIGSTOP)
    try:
        drv.connect_first()
        wait_for(lambda: max(drv.window_pixel(drv.size[0] // 2, height - 20)) < 30, 5)
        drag(title_point("move", drv.size[0]), (80, 40))
        wait_for(lambda: not in_window(8, 2) and in_window(88, 42), 4)
        drv.origin = (ox + 80, oy + 40)
        drv.capture(LIVE_DIR / "10-waiting.png")
        drv.click_point(*title_point("close", drv.size[0]))
        wait_for(lambda: app.poll() is not None, 5)
    finally:
        machine.send_signal(signal.SIGCONT)
    assert app.returncode == 0, app.returncode
    print("The window has small corners, moves, resizes and closes with its own frame.")


def check_controller(work, url, index, machine):
    """Sign in, open a session with one of the computers, drag the button and walk through the menu."""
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
            wait_for(ctrl.is_ready, 15)
            time.sleep(0.5)
            ctrl.capture(LIVE_DIR / "01-first-page.png")
            ctrl.open_login()
            assert app.poll() is None
            ctrl.login_keyboard("alice")
            wait_for(ctrl.is_signed_in, 15)
            assert ctrl.hub_is_visible()
            ctrl.wait_connect_ready(index)
            ctrl.capture(LIVE_DIR / "02-computers.png")

            ctrl.open_page("account", pause=0.45)
            ctrl.capture(LIVE_DIR / "03-account.png")
            ctrl.open_page("program", pause=0.45)
            ctrl.capture(LIVE_DIR / "04-program.png")

            ctrl.open_page("home", pause=0.35)
            ctrl.connect_first(index)
            wait_for(lambda: "Wayland direct decode" in ctrl_log.read_text(), 12)
            time.sleep(1.2)
            wait_for(lambda: shared_video_buffers(app.pid) == 3, 4)

            # The button goes wherever it is dragged, and the video returns to the compositor.
            dragged = ctrl.drag_session_fab(420, 56, pause=0.35)
            assert dragged == (420, 56), dragged
            wait_for(lambda: shared_video_buffers(app.pid) == 3, 4)
            ctrl.drag_session_fab(12, 12, pause=0.35)

            # The bar lies over the picture. The menu opens alone, and a list only when asked for.
            ctrl.toggle_perf_bar(pause=0.35)
            ctrl.capture(LIVE_DIR / "05-performance.png")
            ctrl.toggle_session_menu(pause=0.45)
            assert ctrl.menu_overlay_is_visible() and not ctrl.popover_is_visible("files")
            ctrl.capture(LIVE_DIR / "06-session-menu.png")
            ctrl.click_session_menu("files", pause=0.6)
            assert ctrl.popover_is_visible("files")
            ctrl.capture(LIVE_DIR / "07-session-inbox.png")
            ctrl.click_session_menu("keys", pause=0.4)
            assert ctrl.popover_is_visible("keys")
            ctrl.capture(LIVE_DIR / "08-session-keys.png")

            # Esc closes the list first and the menu second.
            ctrl.close_session_popover(pause=0.3)
            assert ctrl.menu_overlay_is_visible() and not ctrl.popover_is_visible("keys")
            ctrl.close_session_menu(pause=0.25)
            assert not ctrl.menu_overlay_is_visible()
            ctrl.toggle_perf_bar(pause=0.35)
            wait_for(lambda: shared_video_buffers(app.pid) == 3, 4)

            ctrl.disconnect_shortcut()
            wait_for(ctrl.hub_is_visible, 5)
            time.sleep(0.5)
            ctrl.capture(LIVE_DIR / "09-last-picture.png")
            check_frame(ctrl, app, backdrop, machine)


def check_host_sharing(work, url, browser):
    """Enroll this machine, share it, take a file and stop from the pill."""
    screen_w, screen_h = SCREEN_SIZE
    host_home = work / "gpui_host_home"
    host_home.mkdir()
    backdrop = work / "host_backdrop.png"
    make_host_desktop_backdrop(backdrop, *SCREEN_SIZE)
    with desktop_session(work / "sway_host", backdrop) as hdrv:
        with process(
            BIN / "raydesk",
            env={**hdrv.wayland_env, "HOME": str(host_home), "RAYDESK_SERVER": url},
        ) as host_app:
            wait_for((host_home / ".config/raydesk/machine.json").exists, 15)
            assert host_app.poll() is None
            hdrv.sign_in()
            hdrv.add_this_computer("Wayland Studio")
            hdrv.select_sharing_fps(120, pause=0.3)
            hdrv.capture(LIVE_DIR / "10-own-settings.png")
            hdrv.toggle_sharing(pause=0.6)

            alice_page = sign_in(browser, url)
            connect(alice_page, name="Wayland Studio")
            alice_page.wait_for_function(
                f"() => document.querySelector('video').videoWidth === {screen_w}",
                timeout=10000,
            )

            hdrv.capture(LIVE_DIR / "11-controlled.png")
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
            hdrv.capture(LIVE_DIR / "12-received-file.png")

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
                with host_on(":91", work, url, code_idle, "Studio Linux 工作站") as (_, idle), host_on(
                    ":93", work / "busy_host", url, code_busy, "RTX 渲染节点"
                ) as (busy_log, _):
                    browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
                    bobby_page = sign_in(browser, url, "bobby")
                    connect(bobby_page, random_password(busy_log), name="RTX 渲染节点")
                    bobby_page.wait_for_function(
                        "() => document.querySelector('video').videoWidth === 800", timeout=10000
                    )
                    wait_for(lambda: any(d["busy"] for d in alice.orgs()[0]["devices"]), 5)

                    names = [each["name"] for each in alice.orgs()[0]["devices"] if each["online"]]
                    check_controller(work, url, names.index("Studio Linux 工作站"), idle)
                    check_host_sharing(work, url, browser)
                    browser.close()
    print("Desktop windows, session menu, host sharing and their Wayland screenshots passed.")


if __name__ == "__main__":
    main()
