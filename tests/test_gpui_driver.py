"""Unit tests for GPUI window geometry, surface probes, and E2E harness helpers."""
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import sys
from pathlib import Path
import threading
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))

import gpui_driver as gd
import harness


class GpuiGeometryTests(unittest.TestCase):
    def test_session_toolbar_and_inbox_drawer_track_window_width(self):
        self.assertEqual(gd.LAUNCHER_SIZE, (780, 520))
        self.assertEqual(gd.RAIL_WIDTH, 52)
        self.assertEqual(gd.SESSION_BAR_HEIGHT, 26)
        self.assertEqual(gd.DISCONNECT_ANCHOR_RGB, (225, 29, 72))

        expected_files = {
            780: (630, 13),
            800: (650, 13),
            1572: (1422, 13),
            1600: (1450, 13),
            1920: (1770, 13),
        }
        expected_downloads = {
            780: (734, 126),
            800: (754, 126),
            1572: (1526, 126),
            1600: (1554, 126),
            1920: (1874, 126),
        }
        for width in (780, 800, 1572, 1600, 1920):
            self.assertEqual(gd.session_bar_point("files", width), expected_files[width])
            self.assertEqual(gd.inbox_download_point(0, width), expected_downloads[width])

        self.assertEqual(gd.session_bar_point("telemetry", 780), (190, 13))
        self.assertEqual(gd.session_bar_point("push", 780), (489, 13))
        self.assertEqual(gd.session_bar_point("pull", 780), (565, 13))
        self.assertEqual(gd.session_bar_point("fullscreen", 780), (685, 13))
        self.assertEqual(gd.session_bar_point("disconnect", 780), (746, 13))
        self.assertEqual(gd.inbox_download_point(1, 780), (734, 161))

        self.assertEqual(gd.session_bar_offset_from_disconnect("files"), 116)
        self.assertEqual(gd.session_bar_offset_from_disconnect("pull"), 181)
        self.assertEqual(gd.session_bar_offset_from_disconnect("push"), 257)
        self.assertEqual(gd.session_bar_offset_from_disconnect("fullscreen"), 61)

        self.assertEqual(gd.fullscreen_trigger_point(1152), (576, 1))
        self.assertEqual(gd.fullscreen_capsule_point("fullscreen", 1152), (819, 20))
        self.assertEqual(gd.FULLSCREEN_TOP_PROBE, (340, 11))

    def test_hub_rail_and_device_actions_scale_across_window_widths(self):
        self.assertEqual(gd.rail_tab_point("devices", 520), (26, 60))
        self.assertEqual(gd.rail_tab_point("org", 520), (26, 98))
        self.assertEqual(gd.rail_tab_point("sharing", 520), (26, 136))
        self.assertEqual(gd.rail_tab_point("palette", 520), (26, 174))
        self.assertEqual(gd.rail_tab_point("theme", 520), (26, 397))
        self.assertEqual(gd.rail_tab_point("password", 520), (26, 433))
        self.assertEqual(gd.rail_tab_point("logout", 520), (26, 496))

        self.assertEqual(gd.add_device_point(780), (722, 31))
        self.assertEqual(gd.org_header_action_point("create", 780), (635, 31))
        self.assertEqual(gd.org_header_action_point("join", 780), (723, 31))
        self.assertEqual(gd.org_invite_point(780), (710, 82))
        self.assertEqual(gd.member_remove_point(1, 780), (729, 172))
        self.assertEqual(gd.modal_confirm_point(780, 520), (522, 290))

        expected_connect = {
            780: (726, 80),
            800: (746, 80),
            1572: (1518, 80),
            1600: (1546, 80),
            1920: (1866, 80),
        }
        for width, pt in expected_connect.items():
            self.assertEqual(gd.device_action_point("connect", 0, width), pt)
        self.assertEqual(gd.device_action_point("rename", 0, 780), (617, 80))
        self.assertEqual(gd.device_action_point("forget", 0, 780), (671, 80))
        self.assertEqual(gd.device_action_point("connect", 1, 780), (726, 122))

    def test_host_sharing_and_floating_overlay_geometry(self):
        self.assertEqual(gd.SHARING_PILL_SIZE, (276, 36))
        self.assertEqual(gd.SHARING_PILL_FILE_SIZE, (276, 58))
        self.assertEqual(gd.CONSENT_CARD_SIZE, (308, 172))
        self.assertEqual(gd.centered_origin(1280, 800), (250, 140))

        self.assertEqual(gd.auth_host_sharing_point(780), (727, 16))
        self.assertEqual(gd.sharing_theme_toggle_point(780), (676, 16))
        self.assertEqual(gd.sharing_fps_point(30, 780), (283, 171))
        self.assertEqual(gd.sharing_fps_point(60, 780), (390, 171))
        self.assertEqual(gd.sharing_fps_point(120, 780), (497, 171))
        self.assertEqual(gd.sharing_unattended_point(780), (390, 208))
        self.assertEqual(gd.sharing_start_point(780), (390, 247))
        self.assertEqual(gd.sharing_unlink_point(780), (390, 284))
        self.assertEqual(gd.sharing_confirm_unlink_point(780), (390, 203))

        self.assertEqual(gd.consent_button_point(allow=True), (227, 147))
        self.assertEqual(gd.consent_button_point(allow=False), (81, 147))
        self.assertEqual(gd.consent_button_point(allow=True, screen_width=1280), (1187, 203))
        self.assertEqual(gd.sharing_pill_button_point("stop"), (245, 18))
        self.assertEqual(gd.sharing_pill_button_point("stop", screen_width=1280), (1237, 30))
        self.assertEqual(gd.consent_surface_probe_point(screen_width=1280), (975, 130))

    def test_video_canvas_sizes_and_letterboxed_points(self):
        self.assertEqual(gd.window_size_for_canvas(800, 600), (800, 626))
        self.assertEqual(gd.window_size_for_canvas(800, 592), (800, 618))
        self.assertEqual(gd.window_size_for_canvas(1600, 1200), (1600, 1226))
        self.assertEqual(gd.window_size_for_canvas(1920, 1080), (1920, 1106))
        self.assertEqual(gd.window_size_for_canvas(1152, 800, fullscreen=True), (1152, 800))

        self.assertEqual(gd.canvas_point(800, 626, 0.5, 0.5), (400, 326))
        self.assertEqual(gd.canvas_point(800, 626, 0.25, 0.5), (200, 326))
        self.assertEqual(gd.canvas_point(800, 626, 0.75, 0.5), (600, 326))
        self.assertEqual(gd.canvas_point(800, 618, 0.5, 0.5), (400, 322))
        self.assertEqual(gd.canvas_point(1600, 1226, 0.5, 0.5), (800, 626))
        self.assertEqual(gd.canvas_point(1040, 712, 0.5, 0.5), (520, 369))
        self.assertEqual(gd.canvas_point(904, 664, 0.5, 0.5), (452, 345))
        self.assertEqual(gd.canvas_point(1152, 800, 0.5, 0.5, fullscreen=True), (576, 400))
        # 16:9 source (1920x1080) inside 800x600 canvas fits 800x450 at y=[101..551]
        self.assertEqual(
            gd.canvas_point(800, 626, 0.5, 0.0, source_size=(1920, 1080)),
            (400, 101),
        )
        self.assertEqual(
            gd.canvas_point(800, 626, 0.5, 1.0, source_size=(1920, 1080)),
            (400, 551),
        )
        self.assertEqual(gd.direct_surface_bounds(800, 626, (800, 600)), (0, 26, 800, 600))
        self.assertEqual(gd.direct_surface_bounds(800, 618, (800, 600)), (6, 26, 789, 592))
        self.assertEqual(gd.direct_surface_bounds(1600, 1226, (800, 600)), (0, 26, 1600, 1200))
        self.assertEqual(gd.direct_surface_bounds(1040, 712, (1920, 1080))[1], 77)
        self.assertEqual(gd.direct_surface_bounds(960, 628, (1920, 1080))[1], 57)

    def test_theme_luminance_and_disconnect_anchor_detection(self):
        self.assertTrue(gd.is_porcelain_light((245, 246, 248)))
        self.assertFalse(gd.is_porcelain_light((18, 19, 22)))
        self.assertTrue(gd.is_graphite_dark((18, 19, 22)))
        self.assertFalse(gd.is_graphite_dark((245, 246, 248)))
        self.assertTrue(gd.is_hub_background((245, 246, 248)))
        self.assertTrue(gd.is_hub_background((20, 22, 28)))
        self.assertFalse(gd.is_hub_background((229, 47, 47)))
        self.assertTrue(gd.is_primary_accent((37, 99, 235)))
        self.assertFalse(gd.is_primary_accent((220, 220, 220)))
        self.assertTrue(gd.is_dominant_channel((20, 190, 40), 1))
        self.assertFalse(gd.is_dominant_channel((140, 140, 140), 1))

        self.assertEqual(gd.modal_scrim_probe_point(780, 520), (756, 496))
        self.assertTrue(gd.is_modal_scrim_clear((245, 246, 248)))
        self.assertFalse(gd.is_modal_scrim_clear((190, 193, 199)))
        self.assertTrue(gd.is_modal_scrim_clear((18, 19, 22)))
        self.assertFalse(gd.is_modal_scrim_clear((9, 10, 13)))

        class FakeSurface:
            size = (1040, 60)

            def getpixel(self, xy):
                x, y = xy
                if 980 <= x <= 1031 and 18 <= y <= 37:
                    return (225, 29, 72)
                return (245, 246, 248)

        anchor = gd.locate_disconnect_anchor(FakeSurface(), min_pixels=100)
        self.assertEqual(anchor, (1005, 27))
        self.assertEqual(gd.anchor_session_bar_point(anchor, "files"), (889, 27))
        self.assertEqual(gd.anchor_session_bar_point(anchor, "pull"), (824, 27))
        self.assertEqual(gd.anchor_session_bar_point(anchor, "push"), (748, 27))

    def test_semantic_driver_dispatches_window_and_wayland_actions(self):
        calls = []

        def fake_xdo(*args):
            calls.append(tuple(args))
            return "WIDTH=1572\nHEIGHT=926\nX=10\nY=20"

        drv = gd.GpuiDriver(wid="99", size=(1572, 926), xdo_runner=fake_xdo)
        drv.login_keyboard("alice", "secret-pass", settle=0)
        drv.connect_first_keyboard()
        drv.toggle_session_files(pause=0)
        drv.download_inbox_row(0, pause=0)
        drv.push_clipboard(pause=0)
        drv.pull_clipboard(pause=0)
        drv.toggle_fullscreen(pause=0)

        self.assertIn(("type", "alice"), calls)
        self.assertIn(("key", "Tab"), calls)
        self.assertIn(("type", "secret-pass"), calls)
        self.assertIn(("key", "Return"), calls)
        self.assertIn(("mousemove", "--window", "99", 1422, 13, "click", 1), calls)
        self.assertIn(("mousemove", "--window", "99", 1526, 126, "click", 1), calls)
        self.assertIn(("mousemove", "--window", "99", 1281, 13, "click", 1), calls)
        self.assertIn(("mousemove", "--window", "99", 1357, 13, "click", 1), calls)
        self.assertIn(("mousemove", "--window", "99", 1477, 13, "click", 1), calls)

        wl_calls = []
        wl = gd.GpuiDriver(
            origin=(250, 140),
            size=(780, 520),
            xdo_runner=lambda *a: wl_calls.append(tuple(a)) or "",
        )
        wl.switch_rail_tab("org", pause=0)
        wl.click_add_device(pause=0)
        wl.click_device_action("rename", row=0, pause=0)
        wl.open_host_sharing(pause=0)
        wl.select_sharing_fps(120, pause=0)
        wl.toggle_unattended(pause=0)
        wl.approve_consent(screen_width=1280, pause=0)

        self.assertIn(("mousemove", 276, 238, "click", 1), wl_calls)
        self.assertIn(("mousemove", 972, 171, "click", 1), wl_calls)
        self.assertIn(("mousemove", 867, 220, "click", 1), wl_calls)
        self.assertIn(("mousemove", 977, 156, "click", 1), wl_calls)
        self.assertIn(("mousemove", 747, 311, "click", 1), wl_calls)
        self.assertIn(("mousemove", 640, 348, "click", 1), wl_calls)
        self.assertIn(("mousemove", 1187, 203, "click", 1), wl_calls)


class HarnessTests(unittest.TestCase):
    def test_process_wait_for_and_http_enrollment_client(self):
        host_addr, port = harness.free_port()
        self.assertEqual(host_addr, "127.0.0.1")
        self.assertGreater(port, 0)

        with harness.process(sys.executable, "-c", "import time; time.sleep(10)") as proc:
            self.assertIsNone(proc.poll())
        self.assertIsNotNone(proc.poll())

        sessions = {}
        issued = []

        class StubHandler(BaseHTTPRequestHandler):
            def log_message(self, fmt, *args):
                return

            def _read_json(self):
                length = int(self.headers.get("Content-Length", "0"))
                raw = self.rfile.read(length) if length else b"{}"
                return json.loads(raw or b"{}")

            def _send_json(self, code, payload, cookie=None):
                body = json.dumps(payload).encode()
                self.send_response(code)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                if cookie:
                    self.send_header("Set-Cookie", cookie)
                self.end_headers()
                self.wfile.write(body)

            def _authed_user(self):
                cookie = self.headers.get("Cookie", "")
                for part in cookie.split(";"):
                    part = part.strip()
                    if part.startswith("raydesk="):
                        return sessions.get(part.split("=", 1)[1])
                return None

            def do_GET(self):
                user = self._authed_user()
                if self.path == "/api/me":
                    if not user:
                        self._send_json(401, {"error": "unauthorized"})
                        return
                    self._send_json(200, {"name": user, "orgs": [{"id": 1, "name": "Studio"}]})
                    return
                self._send_json(404, {})

            def do_POST(self):
                body = self._read_json()
                if self.path == "/api/register":
                    token = f"tok-{body['name']}"
                    sessions[token] = body["name"]
                    self._send_json(200, {"name": body["name"]}, cookie=f"raydesk={token}; Path=/")
                    return
                user = self._authed_user()
                if not user:
                    self._send_json(401, {"error": "unauthorized"})
                    return
                if self.path == "/api/orgs/1/pairings":
                    code = "P" * 43
                    issued.append((user, code))
                    self._send_json(200, {"code": code})
                    return
                if self.path == "/api/orgs":
                    self._send_json(200, {"id": 2, "name": body["name"]})
                    return
                if self.path == "/api/password":
                    sessions.clear()
                    self._send_json(200, {})
                    return
                self._send_json(404, {})

        httpd = HTTPServer(("127.0.0.1", 0), StubHandler)
        url = f"http://127.0.0.1:{httpd.server_address[1]}"
        thread = threading.Thread(target=httpd.serve_forever, daemon=True)
        thread.start()
        try:
            alice = harness.AccountClient.register(url, "alice")
            self.assertEqual(alice.me_status(), 200)
            self.assertEqual(alice.orgs()[0]["name"], "Studio")
            self.assertEqual(alice.create_org("Graphics"), 2)
            code = alice.issue_pairing(1)
            self.assertEqual(len(code), 43)
            self.assertEqual(issued, [("alice", "P" * 43)])
            alice.change_password(harness.DEFAULT_PASSWORD, "new-long-passphrase")
            self.assertEqual(alice.me_status(), 401)
        finally:
            httpd.shutdown()
            httpd.server_close()


if __name__ == "__main__":
    unittest.main()
