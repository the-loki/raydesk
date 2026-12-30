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
    def test_zero_bar_session_fab_free_drag_and_compact_parsec_menu_geometry(self):
        self.assertEqual(gd.LAUNCHER_SIZE, (780, 520))
        self.assertEqual(gd.RAIL_WIDTH, 54)
        self.assertEqual(gd.SESSION_BAR_HEIGHT, 0)
        self.assertEqual(gd.FAB_SIZE, 36)
        self.assertEqual(gd.FAB_DEFAULT_ORIGIN, 12)
        self.assertEqual(gd.EDGE_MARGIN, 8)
        self.assertEqual(gd.MENU_WIDTH, 188)
        self.assertEqual(gd.MENU_HEIGHT, 250)

        # Default (12, 12) and arbitrary clamped positions.
        self.assertEqual(gd.clamp_fab_pos(12, 12, 780, 520), (12, 12))
        self.assertEqual(gd.clamp_fab_pos(-50, 0, 780, 520), (8, 8))
        self.assertEqual(gd.clamp_fab_pos(999, 999, 780, 520), (736, 476))
        self.assertEqual(gd.session_fab_point((12, 12), 780, 520), (30, 30))
        self.assertEqual(gd.session_fab_point((420, 260), 780, 520), (438, 278))

        # Default top-left (12, 12): menu at (12, 56), popover to right at (208, 56).
        layout = gd.compute_overlay_layout((12, 12), (780, 520), "files")
        self.assertEqual(layout["fab"], (12, 12))
        self.assertEqual(layout["menu"], (12, 56))
        self.assertEqual(layout["popover"], (208, 56))

        # Dragged to bottom-right (736, 476): menu flips left & above; popover flips left of menu.
        br = gd.compute_overlay_layout((736, 476), (780, 520), "files")
        self.assertEqual(br["fab"], (736, 476))
        self.assertEqual(br["menu"], (584, 218))
        self.assertEqual(br["popover"], (320, 218))

        self.assertEqual(gd.session_menu_point("perf"), (106, 117))
        self.assertEqual(gd.session_menu_point("keys"), (106, 149))
        self.assertEqual(gd.session_menu_point("clipboard"), (106, 181))
        self.assertEqual(gd.session_menu_point("files"), (106, 213))
        self.assertEqual(gd.session_menu_point("fullscreen"), (106, 245))
        self.assertEqual(gd.session_menu_point("disconnect"), (106, 284))

        self.assertEqual(gd.session_popover_point("key-cad"), (266, 105))
        self.assertEqual(gd.session_popover_point("key-win"), (369, 105))
        self.assertEqual(gd.session_popover_point("push"), (269, 109))
        self.assertEqual(gd.session_popover_point("pull"), (379, 109))
        self.assertEqual(gd.inbox_download_point(0), (433, 116))
        self.assertEqual(gd.inbox_download_point(1), (433, 145))

    def test_hub_rail_and_hero_card_grid_scale_across_window_widths(self):
        self.assertEqual(gd.rail_tab_point("devices", 520), (27, 72))
        self.assertEqual(gd.rail_tab_point("org", 520), (27, 116))
        self.assertEqual(gd.rail_tab_point("sharing", 520), (27, 160))
        self.assertEqual(gd.rail_tab_point("palette", 520), (27, 204))
        self.assertEqual(gd.rail_tab_point("password", 520), (27, 423))
        self.assertEqual(gd.rail_tab_point("logout", 520), (27, 493))
        with self.assertRaises(ValueError):
            gd.rail_tab_point("theme", 520)

        self.assertEqual(gd.add_device_point(780), (718, 24))
        self.assertEqual(gd.org_header_action_point("create", 780), (550, 24))
        self.assertEqual(gd.org_header_action_point("join", 780), (632, 24))
        self.assertEqual(gd.org_invite_point(780), (720, 24))
        self.assertEqual(gd.member_remove_point(1, 780), (725, 231))
        self.assertEqual(gd.modal_confirm_point(780, 520), (520, 294))

        # 780px launcher: 2 columns, card_w = (780 - 54 - 32 - 12) / 2 = 341px.
        # Card 0: left=70, right=411, footer_y=196.
        self.assertEqual(gd.device_action_point("connect", 0, 780), (369, 196))
        self.assertEqual(gd.device_action_point("forget", 0, 780), (322, 196))
        self.assertEqual(gd.device_action_point("rename", 0, 780), (291, 196))
        # Card 1 sits in column 1 on row 0; Card 2 sits in column 0 on row 1.
        self.assertEqual(gd.device_action_point("connect", 1, 780), (722, 196))
        self.assertEqual(gd.device_action_point("connect", 2, 780), (369, 367))
        # >=1020px switches cleanly to 3 columns.
        self.assertEqual(gd.device_action_point("connect", 2, 1080)[1], 196)

    def test_host_sharing_and_bottom_right_floating_overlay_geometry(self):
        self.assertEqual(gd.SHARING_PILL_SIZE, (288, 38))
        self.assertEqual(gd.SHARING_PILL_FILE_SIZE, (288, 64))
        self.assertEqual(gd.CONSENT_CARD_SIZE, (324, 186))
        self.assertEqual(gd.centered_origin(1280, 800), (250, 140))

        self.assertEqual(gd.auth_host_sharing_point(780), (718, 29))
        self.assertEqual(gd.sharing_back_point(780), (722, 26))
        self.assertEqual(gd.sharing_fps_point(30, 780), (408, 162))
        self.assertEqual(gd.sharing_fps_point(60, 780), (534, 162))
        self.assertEqual(gd.sharing_fps_point(120, 780), (660, 162))
        self.assertEqual(gd.sharing_unattended_point(780), (534, 262))
        self.assertEqual(gd.sharing_start_point(780), (534, 444))
        self.assertEqual(gd.sharing_unlink_point(780), (177, 450))
        self.assertEqual(gd.sharing_confirm_unlink_point(780), (145, 449))

        self.assertEqual(gd.floating_window_origin(1280, "pill"), (980, 12))
        self.assertEqual(gd.floating_window_origin(1280, "consent", 800), (940, 598))
        self.assertEqual(gd.consent_button_point(allow=True), (238, 156))
        self.assertEqual(gd.consent_button_point(allow=False), (86, 156))
        self.assertEqual(gd.consent_button_point(allow=True, screen_width=1280, screen_height=800), (1178, 754))
        self.assertEqual(gd.sharing_pill_button_point("stop"), (255, 19))
        self.assertEqual(gd.sharing_pill_button_point("stop", screen_width=1280), (1235, 31))
        self.assertEqual(gd.consent_surface_probe_point(screen_width=1280, screen_height=800), (956, 698))

    def test_full_canvas_video_sizes_and_letterboxed_points(self):
        self.assertEqual(gd.window_size_for_canvas(800, 600), (800, 600))
        self.assertEqual(gd.window_size_for_canvas(800, 592), (800, 592))
        self.assertEqual(gd.window_size_for_canvas(1600, 1200), (1600, 1200))
        self.assertEqual(gd.window_size_for_canvas(1152, 800, fullscreen=True), (1152, 800))

        self.assertEqual(gd.canvas_point(800, 600, 0.5, 0.5), (400, 300))
        self.assertEqual(gd.canvas_point(800, 600, 0.25, 0.5), (200, 300))
        self.assertEqual(gd.canvas_point(800, 600, 0.75, 0.5), (600, 300))
        self.assertEqual(gd.canvas_point(800, 592, 0.5, 0.5), (400, 296))
        self.assertEqual(gd.canvas_point(1600, 1200, 0.5, 0.5), (800, 600))
        self.assertEqual(gd.canvas_point(1040, 712, 0.5, 0.5), (520, 356))
        self.assertEqual(gd.canvas_point(904, 664, 0.5, 0.5), (452, 332))
        self.assertEqual(gd.canvas_point(1152, 800, 0.5, 0.5, fullscreen=True), (576, 400))
        # 16:9 source (1920x1080) inside 800x600 canvas fits 800x450 at y=[75..525]
        self.assertEqual(
            gd.canvas_point(800, 600, 0.5, 0.0, source_size=(1920, 1080)),
            (400, 75),
        )
        self.assertEqual(
            gd.canvas_point(800, 600, 0.5, 1.0, source_size=(1920, 1080)),
            (400, 525),
        )
        self.assertEqual(gd.direct_surface_bounds(800, 600, (800, 600)), (0, 0, 800, 600))
        self.assertEqual(gd.direct_surface_bounds(800, 592, (800, 600)), (6, 0, 789, 592))
        self.assertEqual(gd.direct_surface_bounds(1600, 1200, (800, 600)), (0, 0, 1600, 1200))

    def test_twilight_slate_surface_accent_and_scrim_probes(self):
        self.assertTrue(gd.is_twilight_slate((44, 52, 72)))
        self.assertTrue(gd.is_twilight_slate((53, 63, 87)))
        self.assertTrue(gd.is_twilight_slate((43, 52, 74)))
        self.assertFalse(gd.is_twilight_slate((13, 16, 24)))
        self.assertFalse(gd.is_twilight_slate((242, 244, 248)))
        self.assertTrue(gd.is_hub_background((44, 52, 72)))
        self.assertFalse(gd.is_hub_background((13, 16, 24)))
        self.assertFalse(gd.is_hub_background((242, 244, 248)))
        self.assertFalse(gd.is_hub_background((229, 47, 47)))
        self.assertTrue(gd.is_primary_accent((65, 108, 227)))
        self.assertTrue(gd.is_primary_accent((56, 98, 214)))
        self.assertTrue(gd.is_brand_blue((47, 143, 230)))
        self.assertFalse(gd.is_primary_accent((220, 220, 220)))
        self.assertTrue(gd.is_dominant_channel((20, 190, 40), 1))
        self.assertFalse(gd.is_dominant_channel((140, 140, 140), 1))

        self.assertEqual(gd.modal_scrim_probe_point(780, 520), (756, 496))
        self.assertTrue(gd.is_modal_scrim_clear((44, 52, 72)))
        self.assertFalse(gd.is_modal_scrim_clear((29, 36, 51)))

    def test_semantic_driver_dispatches_compact_menu_popovers_and_free_drag(self):
        calls = []

        def fake_xdo(*args):
            calls.append(tuple(args))
            return "WIDTH=800\nHEIGHT=600\nX=10\nY=20"

        drv = gd.GpuiDriver(wid="99", size=(800, 600), xdo_runner=fake_xdo)
        drv.login_keyboard("alice", "secret-pass", settle=0)
        drv.connect_first_keyboard()
        drv.open_session_inbox(pause=0)
        drv.download_inbox_row(0, pause=0)
        drv.close_session_menu(pause=0)
        drv.push_clipboard(pause=0)
        drv.pull_clipboard(pause=0)
        drv.toggle_fullscreen(pause=0)

        self.assertIn(("type", "alice"), calls)
        self.assertIn(("key", "Tab"), calls)
        self.assertIn(("type", "secret-pass"), calls)
        self.assertIn(("key", "Return"), calls)
        self.assertIn(("mousemove", "--window", "99", 30, 30, "click", 1), calls)
        self.assertIn(("mousemove", "--window", "99", 106, 213, "click", 1), calls)
        self.assertIn(("mousemove", "--window", "99", 433, 116, "click", 1), calls)
        # Opening inbox opened a popover so close_session_menu sends stepped Esc twice.
        self.assertEqual(calls.count(("key", "Escape")), 2)
        self.assertIn(("mousemove", "--window", "99", 106, 181, "click", 1), calls)
        self.assertIn(("mousemove", "--window", "99", 269, 109, "click", 1), calls)
        self.assertIn(("mousemove", "--window", "99", 379, 109, "click", 1), calls)
        self.assertIn(("mousemove", "--window", "99", 106, 245, "click", 1), calls)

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
        wl.approve_consent(screen_width=1280, screen_height=800, pause=0)

        self.assertIn(("mousemove", 277, 256, "click", 1), wl_calls)
        self.assertIn(("mousemove", 968, 164, "click", 1), wl_calls)
        self.assertIn(("mousemove", 541, 336, "click", 1), wl_calls)
        self.assertIn(("mousemove", 968, 169, "click", 1), wl_calls)
        self.assertIn(("mousemove", 910, 302, "click", 1), wl_calls)
        self.assertIn(("mousemove", 784, 402, "click", 1), wl_calls)
        self.assertIn(("mousemove", 1178, 754, "click", 1), wl_calls)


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

    def test_connect_button_patch_tolerates_center_glyph_pixels(self):
        # 21x15 pill patch filled with primary accent blue, with an antialiased text stroke at center.
        accent = bytes([230, 120, 68, 255])
        glyph = bytes([245, 187, 124, 255])
        patch = bytearray(accent * (21 * 15))
        for idx in range(140, 175):
            patch[idx * 4 : idx * 4 + 4] = glyph
        self.assertTrue(gd.bgrx_has_primary_accent(bytes(patch)))
        self.assertFalse(gd.bgrx_has_primary_accent(glyph * (21 * 15)))


if __name__ == "__main__":
    unittest.main()
