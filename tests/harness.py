"""Process, display, TURN relay, and HTTP account/enrollment test harness."""
from contextlib import contextmanager
from functools import partialmethod
import http.cookiejar
import json
import os
from pathlib import Path
import re
import socket
import subprocess as sp
import sys
import time
import urllib.error
import urllib.request

BIN = Path(os.getenv("BIN", "target/debug"))
ART = Path("target/qa")
ART.mkdir(parents=True, exist_ok=True)
DEFAULT_PASSWORD = "test-passphrase-long"

# Tests look for the Chinese texts. Without this, programs and pages follow the machine that runs them.
# Naming a locale that is not installed would keep Chromium from opening files with Chinese names.
os.environ["LANGUAGE"] = "zh_CN"
try:
    from playwright.sync_api import Browser
except ImportError:  # Some packages are tested without a browser.
    pass
else:
    Browser.new_page = partialmethod(Browser.new_page, locale="zh-CN")
    Browser.new_context = partialmethod(Browser.new_context, locale="zh-CN")


@contextmanager
def process(*args, env=None, **kwargs):
    proc = sp.Popen(args, env={**os.environ, **(env or {})}, **kwargs)
    try:
        yield proc
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(5)
            except sp.TimeoutExpired:
                proc.kill()
                proc.wait()


def wait_for(condition, timeout=10, interval=0.05):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if value := condition():
            return value
        time.sleep(interval)
    raise TimeoutError(f"condition timed out in {timeout}s")


def free_port(bind_host="127.0.0.1"):
    with socket.socket() as sock:
        sock.bind((bind_host, 0))
        return sock.getsockname()


@contextmanager
def server(work, env=None, addr=None):
    addr = addr or free_port()
    with process(
        BIN / "raydesk-server",
        env={
            "RAYDESK_LISTEN": f"{addr[0]}:{addr[1]}",
            "RAYDESK_DB": str(Path(work) / "db"),
            **(env or {}),
        },
    ) as service:
        def ready():
            assert service.poll() is None
            with socket.socket() as probe:
                return probe.connect_ex(addr) == 0

        wait_for(ready)
        yield f"http://{addr[0]}:{addr[1]}"


@contextmanager
def network(work, relay=None):
    use_relay = ("--relay" in sys.argv) if relay is None else bool(relay)
    if not use_relay:
        yield {}
        return
    ip = socket.gethostbyname(socket.gethostname())
    yield {
        "RAYDESK_RELAY_LISTEN": f"{ip}:0",
        "RAYDESK_PUBLIC_IP": ip,
        "RAYDESK_RELAY_ONLY": "1",
    }


ASSET_TYPES = {
    ".html": "text/html",
    ".js": "text/javascript",
    ".css": "text/css",
    ".svg": "image/svg+xml",
    ".png": "image/png",
    ".otf": "font/otf",
}


def verify_assets(url, context=None):
    for asset in sorted(Path("web").iterdir()):
        path = "/" if asset.name == "index.html" else "/" + asset.name
        with urllib.request.urlopen(url + path, context=context, timeout=3) as response:
            content_type = response.headers.get_content_type()
            assert content_type == ASSET_TYPES[asset.suffix], f"{path} is served as {content_type}"
            assert response.read() == asset.read_bytes(), f"Outdated web asset at {path}"


def pair_host(work, url, code, name="Studio Linux"):
    config = Path(work) / "machine.json"
    app = [BIN / "raydesk", "--config", config]
    sp.run(
        [*app, "pair", "--server", url, "--name", name],
        input=code + "\n",
        text=True,
        check=True,
    )
    assert config.stat().st_mode & 0o077 == 0
    return app


def random_password(log):
    """The newest random password in the output of a machine shared from a terminal."""
    found = wait_for(lambda: re.findall(r"随机密码 (\d{8})", Path(log).read_text()))
    return found[-1]


@contextmanager
def host(work, url, code, extra=(), log=None, env=None, name="Studio Linux"):
    app = pair_host(work, url, code, name=name)
    with process(
        *app,
        "run",
        "--inbox",
        Path(work) / "inbox",
        *extra,
        stderr=log,
        env=env,
    ) as host_process:
        yield host_process


@contextmanager
def x11_display(display_name=":91", screen_spec="800x600x24", high_hz=False, env=None):
    num = display_name.lstrip(":")
    sock_path = Path(f"/tmp/.X11-unix/X{num}")
    if high_hz:
        cmd = (
            "/usr/lib/xorg/Xorg",
            display_name,
            "-config",
            "virtual-120.conf",
            "-noreset",
            "-nolisten",
            "tcp",
        )
        proc_env = {"XDG_DATA_HOME": "/tmp/virtual-xorg", **(env or {})}
    else:
        cmd = ("Xvfb", display_name, "-screen", "0", screen_spec, "-noreset", "-nolisten", "tcp")
        proc_env = env
    with process(*cmd, env=proc_env):
        wait_for(sock_path.exists)
        if high_hz:
            check_env = {**os.environ, **(env or {}), "DISPLAY": display_name}
            modes = sp.check_output(["xrandr", "--current"], env=check_env, text=True)
            assert re.search(r"1920x1270.*\b120\.00\*", modes), "Expected active 120 Hz Xorg mode"
        yield display_name


def add_resolution(width, height, screen=None):
    """The monitor of Xvfb starts with a single resolution. Sessions offer those it has when they begin."""
    from Xlib import display
    from Xlib.ext import randr  # noqa: F401, adds the requests to the display

    x11 = display.Display(screen)
    try:
        root = x11.screen().root
        timing = (width * height * 60, width, width, width, 0, height, height, height)
        name = f"{width}x{height}"
        mode = root.xrandr_create_mode((0, width, height, *timing, len(name), 0), name).mode
        x11.xrandr_add_output_mode(root.xrandr_get_screen_resources().outputs[0], mode)
        x11.sync()
    finally:
        x11.close()


def remote_screen(screen=None):
    """The size of a screen and where its pointer is."""
    from Xlib import display

    x11 = display.Display(screen)
    try:
        root = x11.screen().root
        size, pointer = root.get_geometry(), root.query_pointer()
        return (size.width, size.height), (pointer.root_x, pointer.root_y)
    finally:
        x11.close()


@contextmanager
def sway_compositor(
    work,
    outer_display,
    width=1280,
    height=800,
    bg_png=None,
    float_main=False,
    env=None,
):
    work_dir = Path(work)
    cfg = work_dir / "sway.cfg"
    bg_rule = f"bg {bg_png} fill" if bg_png else "bg #223046 solid_color"
    float_rule = (
        'for_window [app_id="org.raydesk.Raydesk"] floating enable, move position center'
        if float_main
        else ""
    )
    cfg.write_text(
        f"""xwayland disable
default_border none
default_floating_border none
output * mode {width}x{height} {bg_rule}
seat seat0 hide_cursor 0
focus_follows_mouse no
{float_rule}
"""
    )
    comp_env = {
        **os.environ,
        **(env or {}),
        "DISPLAY": outer_display,
        "XDG_RUNTIME_DIR": str(work_dir),
        "WLR_BACKENDS": "x11",
        "WLR_RENDERER": "pixman",
        "WLR_LIBINPUT_NO_DEVICES": "1",
    }
    comp_env.pop("VK_ICD_FILENAMES", None)
    with process("sway", "--unsupported-gpu", "-c", str(cfg), env=comp_env) as comp:
        def wl_socket():
            assert comp.poll() is None
            return next((s.name for s in work_dir.glob("wayland-*") if s.is_socket()), None)

        wl_display = wait_for(wl_socket, 10)
        sway_sock = wait_for(lambda: next(work_dir.glob("sway-ipc.*.sock"), None), 5)
        wl_env = {
            **os.environ,
            **(env or {}),
            "XDG_RUNTIME_DIR": str(work_dir),
            "WAYLAND_DISPLAY": wl_display,
            "SWAYSOCK": str(sway_sock),
            "XDG_SESSION_TYPE": "wayland",
            "XDG_CURRENT_DESKTOP": "sway",
        }
        wl_env.pop("DISPLAY", None)
        wl_env.pop("VK_ICD_FILENAMES", None)
        yield wl_env


class AccountClient:
    """Cookie-backed HTTP client for account, organization, and pairing enrollment."""

    def __init__(self, base_url):
        self.base_url = base_url.rstrip("/")
        self.cookies = http.cookiejar.CookieJar()
        self._opener = urllib.request.build_opener(
            urllib.request.HTTPCookieProcessor(self.cookies)
        )

    def _request(self, method, path, data=None):
        rel = path if path.startswith("/") else "/api/" + path
        payload = None if data is None else json.dumps(data).encode()
        headers = {} if payload is None else {"Content-Type": "application/json"}
        req = urllib.request.Request(
            self.base_url + rel,
            data=payload,
            headers=headers,
            method=method,
        )
        with self._opener.open(req, timeout=5) as resp:
            raw = resp.read()
            return json.loads(raw) if raw else {}

    def get(self, path):
        return self._request("GET", path)

    def post(self, path, data=None):
        return self._request("POST", path, {} if data is None else data)

    def delete(self, path):
        return self._request("DELETE", path)

    def status(self, path):
        rel = path if path.startswith("/") else "/api/" + path
        req = urllib.request.Request(self.base_url + rel, method="GET")
        try:
            with self._opener.open(req, timeout=5) as resp:
                return resp.status
        except urllib.error.HTTPError as err:
            try:
                return err.code
            finally:
                err.close()

    @classmethod
    def register(cls, base_url, name="alice", password=DEFAULT_PASSWORD, key=None):
        client = cls(base_url)
        client.post("register", {"name": name, "password": password, "serverKey": key})
        return client

    @classmethod
    def login(cls, base_url, name="alice", password=DEFAULT_PASSWORD, key=None):
        client = cls(base_url)
        client.post("login", {"name": name, "password": password, "serverKey": key})
        return client

    def me(self):
        return self.get("me")

    def me_status(self):
        return self.status("me")

    def orgs(self):
        return self.me()["orgs"]

    def create_org(self, name):
        return self.post("orgs", {"name": name})["id"]

    def issue_pairing(self, org_id=1):
        code = self.post(f"orgs/{org_id}/pairings", {})["code"]
        assert len(code) >= 32
        return code

    def pair_device(self, code, name="Laptop"):
        return self.post("pair", {"name": name, "code": code})

    def issue_invite(self, org_id=1):
        code = self.post(f"orgs/{org_id}/invites", {})["code"]
        assert len(code) >= 32
        return code

    def join_org(self, code):
        return self.post("join", {"code": code})

    def change_password(self, current_password, new_password):
        return self.post(
            "password",
            {"currentPassword": current_password, "newPassword": new_password},
        )


def register_host_code(url, name="alice", password=DEFAULT_PASSWORD, org_id=1):
    return AccountClient.register(url, name=name, password=password).issue_pairing(org_id)


def check_final_pointer(screen, x=600):
    from Xlib import display

    connection = display.Display(screen)
    try:
        root = connection.screen().root
        wait_for(lambda: abs(root.query_pointer().root_x - x) < 3, 2)
    finally:
        connection.close()


def check_drag(work, screen=None):
    log = Path(work) / "buttons"
    wait_for(lambda: len(log.read_text().splitlines()) >= 2, 2)
    clicks = log.read_text().splitlines()
    assert len(clicks) == 2, clicks
    for line, event, x in zip(clicks, ["ButtonPress", "ButtonRelease"], [200, 400]):
        kind, px, py = line.split()
        assert kind == event and abs(int(px) - x) < 3 and abs(int(py) - 300) < 3, clicks
    check_final_pointer(screen)
    print("An overtaking pointer preserved the drag endpoints and final position.")


def check_wheel(work, x, screen=None):
    log = Path(work) / "buttons"
    wait_for(lambda: log.read_text(), 2)
    clicks = log.read_text().splitlines()
    assert len(clicks) == 1, clicks
    kind, px, py = clicks[0].split()
    assert kind == "ButtonPress" and abs(int(px) - x) < 3 and abs(int(py) - 300) < 3, clicks
    check_final_pointer(screen)
    print("Wheel reached the target despite a missing move.")

