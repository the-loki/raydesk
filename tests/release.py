"""Check the files offered on a release page, using stand-ins for the packages."""
import hashlib
import json
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import tomllib

version = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
apps = ("raydesk", "raydesk-host", "raydesk-server")
packages = [f"raydesk-{version}-windows-x86_64.zip"]
packages += [f"{app}-{version}-1-x86_64.pkg.tar.zst" for app in apps]
for suite in (12, 13):
    packages.append(f"raydesk-{version}-debian{suite}-amd64.tar.gz")
    packages += [f"{app}_{version}-1~deb{suite}_amd64.deb" for app in apps]


def collect(root, names):
    source, target = root/"packages", root/"release"
    source.mkdir()
    for name in names:
        (source/name).write_text(name)
    run = sp.run([sys.executable, "deploy/release.py", source, target], capture_output=True, text=True)
    return run, target


with tempfile.TemporaryDirectory() as tmp:
    run, release = collect(Path(tmp), packages)
    assert run.returncode == 0, run.stderr
    assets = {p.name: p.read_bytes() for p in (release/"assets").iterdir()}
    # GitHub replaces "~" in the names of uploaded files, which would break the checksum list.
    assert f"raydesk-host_{version}-1.deb13_amd64.deb" in assets
    assert not any("~" in name for name in assets)
    listed = dict(reversed(line.split("  ")) for line in assets["SHA256SUMS"].decode().splitlines())
    assert set(listed) == set(assets) - {"SHA256SUMS"} and len(listed) == len(packages) + 1
    assert all(hashlib.sha256(assets[name]).hexdigest() == digest for name, digest in listed.items())
    for name in packages:
        assert assets[name.replace("~", ".")] == name.encode()

    bom = json.loads(assets[f"raydesk-{version}.cdx.json"])
    parts = {part["name"]: part for part in bom["components"]}
    assert bom["bomFormat"] == "CycloneDX" and {"gpui", "webrtc", "windows"} <= set(parts)
    assert len(parts["webrtc"]["hashes"][0]["content"]) == 64
    refs = {part["bom-ref"] for part in bom["components"]}
    assert len(refs) == len(bom["components"])
    assert {ref for item in bom["dependencies"] for ref in [item["ref"], *item["dependsOn"]]} <= refs
    server = next(d for d in bom["dependencies"] if d["ref"].startswith("pkg:cargo/raydesk-server@"))
    assert any(ref.startswith("pkg:cargo/axum@") for ref in server["dependsOn"])

    notes = (release/"notes.md").read_text()
    assert "$" not in notes and f"raydesk-{version}-windows-x86_64.zip" in notes
    assert "gh attestation verify" in notes and "SmartScreen" in notes

for names in (packages[1:], [*packages, "machine.json"]):
    with tempfile.TemporaryDirectory() as tmp:
        run, release = collect(Path(tmp), names)
        assert run.returncode != 0 and not release.exists(), names
print("Release files, checksums, component list and notes passed.")
