"""Check the offline installation guide and the exact files in the complete download."""
import hashlib
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib
import zipfile

from playwright.sync_api import expect, sync_playwright


version = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
prefix = "raydesk-"+version
files = {
    f"{prefix}-debian12-amd64-openh264.tar.gz", f"{prefix}-windows-x86_64.zip",
    f"{prefix}-services-linux-amd64.tar.gz", f"{prefix}-tests.zip", f"{prefix}-report.html",
}
for deb in (12, 13):
    files.add(f"{prefix}-debian{deb}-amd64.tar.gz")
    files.update(f"{app}_{version}-1~deb{deb}_amd64.deb"
                 for app in ("raydesk", "raydesk-host", "raydesk-server"))


def verify(directory):
    archive = directory/f"{prefix}-all.zip"
    listed = {line.split()[1]:line.split()[0] for line in (directory/"SHA256SUMS").read_text().splitlines()}
    assert set(listed) == files | {"index.html"}
    with zipfile.ZipFile(archive) as bundle:
        assert sorted(bundle.namelist()) == sorted(f"{prefix}/{name}" for name in files | {"index.html","SHA256SUMS"})
        for name,digest in listed.items():
            assert hashlib.sha256(bundle.read(f"{prefix}/{name}")).hexdigest() == digest
            assert hashlib.sha256((directory/name).read_bytes()).hexdigest() == digest
        assert bundle.read(f"{prefix}/SHA256SUMS") == (directory/"SHA256SUMS").read_bytes()
    with archive.open("rb") as f:
        assert hashlib.file_digest(f,"sha256").hexdigest() == Path(str(archive)+".sha256").read_text().split()[0]
    with sync_playwright() as pw, pw.chromium.launch(executable_path="/usr/bin/chromium") as browser:
        for width,height in [(1380,880),(360,780)]:
            page=browser.new_page(viewport={"width":width,"height":height},offline=True)
            errors=[]
            page.on("request",lambda r:errors.append(r.url) if r.url.startswith("http") else None)
            page.on("pageerror",lambda e:errors.append(str(e)))
            page.goto((directory/"index.html").resolve().as_uri())
            links=page.locator("a").evaluate_all("els=>els.map(a=>a.getAttribute('href'))")
            assert {href for href in links if not href.startswith('#')} == files | {"SHA256SUMS"}
            for tab,pattern in [("Debian 12","deb12_amd64.deb"),("Debian 13","deb13_amd64.deb"),
                                ("Windows","windows-x86_64.zip"),("OpenH264","openh264.tar.gz")]:
                page.get_by_text(tab,exact=True).first.click()
                selected=page.locator("a[download]:visible").evaluate_all("els=>els.map(a=>a.getAttribute('href'))")
                assert any(name.endswith(pattern) for name in selected),selected
                if tab=="Windows":
                    expect(page.get_by_text("尚未在 Windows 实机验证",exact=False)).to_be_visible()
                assert page.evaluate("document.documentElement.scrollWidth<=innerWidth")
            page.locator('a[href$="-report.html"]').click()
            assert page.url.endswith("-report.html")
            assert not errors,errors
            page.close()
    print("Verified local links, desktop and mobile instructions, checksums and complete archive.")


if len(sys.argv)>1:
    verify(Path(sys.argv[1]))
else:
    with tempfile.TemporaryDirectory() as tmp:
        root=Path(tmp)
        for name in files | {".env","unexpected.zip","machine.json"}:
            (root/name).write_text(name)
        subprocess.run([sys.executable,"deploy/assemble.py",tmp],check=True)
        verify(root)
