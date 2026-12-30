"""Collect the packages of every system into the files of one release page.

usage: python deploy/release.py PACKAGES_DIR RELEASE_DIR
"""
import hashlib
import json
from pathlib import Path
import shutil
from string import Template
import sys
import tomllib

version = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
source, release = map(Path, sys.argv[1:])
expected = {f"raydesk-{version}-windows-x86_64.zip",
            *(f"raydesk-{version}-debian{suite}-amd64.tar.gz" for suite in (12, 13))}
for app in ("raydesk", "raydesk-host", "raydesk-server"):
    expected.add(f"{app}-{version}-1-x86_64.pkg.tar.zst")
    expected.update(f"{app}_{version}-1~deb{suite}_amd64.deb" for suite in (12, 13))


def components():
    """Describe every locked dependency, for all systems, as a CycloneDX document."""
    packages = tomllib.loads(Path("Cargo.lock").read_text())["package"]
    refs = {}
    for pkg in packages:
        ref = f'pkg:cargo/{pkg["name"]}@{pkg["version"]}'
        # The lock file names a dependency without its version when only one version exists.
        refs[pkg["name"]] = refs[f'{pkg["name"]} {pkg["version"]}'] = ref
    return {
        "bomFormat": "CycloneDX", "specVersion": "1.6", "version": 1,
        "metadata": {"component": {"type": "application", "name": "raydesk", "version": version}},
        "components": [{
            "type": "library", "bom-ref": refs[f'{pkg["name"]} {pkg["version"]}'],
            "name": pkg["name"], "version": pkg["version"],
            "purl": refs[f'{pkg["name"]} {pkg["version"]}'],
            **({"hashes": [{"alg": "SHA-256", "content": pkg["checksum"]}]} if "checksum" in pkg else {}),
        } for pkg in packages],
        "dependencies": [{
            "ref": refs[f'{pkg["name"]} {pkg["version"]}'],
            "dependsOn": [refs[name] for name in pkg.get("dependencies", [])],
        } for pkg in packages],
    }


found = {p.name for p in source.iterdir()}
if found != expected:
    sys.exit(f"Missing packages: {sorted(expected-found)}. Unexpected files: {sorted(found-expected)}.")
assets = release/"assets"
assets.mkdir(parents=True)
for name in expected:
    # GitHub replaces "~" in the names of uploaded files.
    shutil.copyfile(source/name, assets/name.replace("~", "."))
(assets/f"raydesk-{version}.cdx.json").write_text(json.dumps(components(), indent=1)+"\n")
sums = "".join(f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}\n" for p in sorted(assets.iterdir()))
(assets/"SHA256SUMS").write_text(sums)
notes = Template(Path("deploy/release-notes.md").read_text()).substitute(version=version)
(release/"notes.md").write_text(notes)
print(sums, end="")
