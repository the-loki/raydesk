"""Unit tests for the driver of Raydesk's windows and for the test harness."""
from http.server import BaseHTTPRequestHandler, HTTPServer
import itertools
import json
import sys
from pathlib import Path
import threading
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))

import gpui_geometry as geometry
import gpui_probes as probes
import harness
from gpui_driver import GpuiDriver


class GeometryTests(unittest.TestCase):
    def test_menu_and_popover_stay_on_screen_and_clear_of_the_button_wherever_it_is_dragged(self):
        def overlaps(a, a_size, b, b_size):
            return all(a[i] < b[i] + b_size[i] and b[i] < a[i] + a_size[i] for i in (0, 1))

        # A session in a window that is too narrow for three columns may lay the list over the menu.
        maximized = (1280, 776)
        fab_size = (geometry.FAB_SIZE, geometry.FAB_SIZE)
        menu_size = (geometry.MENU_WIDTH, geometry.MENU_HEIGHT)
        drags = [(12, 12), (-50, 0), (1999, 0), (0, 999), (1999, 999), (420, 56)]
        for view, drag in itertools.product([geometry.LAUNCHER_SIZE, maximized], drags):
            for popover, pop_size in geometry.POPOVER_SIZES.items():
                with self.subTest(view=view, drag=drag, popover=popover):
                    at = geometry.compute_overlay_layout(drag, view, popover, missing=())
                    for name, size in [("fab", fab_size), ("menu", menu_size), ("popover", pop_size)]:
                        for i in (0, 1):
                            self.assertGreaterEqual(at[name][i], geometry.EDGE_MARGIN)
                            self.assertLessEqual(at[name][i] + size[i], view[i] - geometry.EDGE_MARGIN)
                    self.assertFalse(overlaps(at["fab"], fab_size, at["menu"], menu_size))
                    if view == maximized:
                        self.assertFalse(overlaps(at["menu"], menu_size, at["popover"], pop_size))

    def test_picture_points_follow_the_letterbox(self):
        self.assertEqual(geometry.canvas_point(800, 600, 0.25, 0.5), (200, 300))
        # A 16:9 source in an 800x600 window is 800x450, from y=75 to y=525.
        wide = (1920, 1080)
        self.assertEqual(geometry.canvas_point(800, 600, 0.5, 0.0, source_size=wide), (400, 75))
        self.assertEqual(geometry.canvas_point(800, 600, 0.5, 1.0, source_size=wide), (400, 525))
        self.assertEqual(geometry.direct_surface_bounds(800, 600, wide), (0, 75, 800, 450))
        self.assertEqual(geometry.direct_surface_bounds(800, 592, (800, 600)), (6, 0, 789, 592))


class ProbeTests(unittest.TestCase):
    def test_surfaces_lights_and_pictures_are_told_apart(self):
        self.assertTrue(probes.is_hub_background((236, 236, 238)))
        for other in [(255, 255, 255), (176, 176, 178), (229, 47, 47)]:
            self.assertFalse(probes.is_hub_background(other))
        self.assertTrue(probes.is_floating_surface((255, 255, 255)))
        self.assertFalse(probes.is_floating_surface((243, 243, 244)))
        self.assertTrue(probes.is_controlled((200, 70, 61)))
        self.assertTrue(probes.is_controlled((211, 84, 75)))
        self.assertFalse(probes.is_controlled((236, 236, 238)))
        self.assertTrue(probes.is_account((211, 213, 218)))
        self.assertFalse(probes.is_account((236, 236, 238)))
        self.assertTrue(probes.is_yellow((244, 196, 48)))
        self.assertFalse(probes.is_yellow((220, 220, 220)))
        self.assertTrue(probes.is_green((47, 158, 98)))
        self.assertFalse(probes.is_green((160, 160, 160)))
        self.assertTrue(probes.is_on((20, 21, 24)))
        self.assertTrue(probes.is_on((46, 47, 50)))
        self.assertFalse(probes.is_on((255, 255, 255)))
        self.assertTrue(probes.is_dominant_channel((20, 190, 40), 1))
        self.assertFalse(probes.is_dominant_channel((140, 140, 140), 1))


class DriverTests(unittest.TestCase):
    def test_clicks_are_relative_to_an_x11_window_and_absolute_under_a_compositor(self):
        calls = []
        x11 = GpuiDriver(wid="99", xdo_runner=lambda *a: calls.append(a) or "")
        x11.click_point(30, 40)
        self.assertEqual(calls, [("mousemove", "--window", "99", 30, 40, "click", 1)])

        calls.clear()
        nested = GpuiDriver(origin=(250, 140), xdo_runner=lambda *a: calls.append(a) or "")
        nested.click_point(30, 40)
        self.assertEqual(calls, [("mousemove", 280, 180, "click", 1)])

    def test_closing_the_session_menu_first_closes_an_open_popover(self):
        calls = []
        drv = GpuiDriver(wid="99", xdo_runner=lambda *a: calls.append(a) or "")
        drv.open_session_inbox(pause=0)
        drv.close_session_menu(pause=0)
        self.assertEqual(calls.count(("key", "Escape")), 2)

        calls.clear()
        drv.toggle_session_menu(pause=0)
        drv.close_session_menu(pause=0)
        self.assertEqual(calls.count(("key", "Escape")), 1)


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
