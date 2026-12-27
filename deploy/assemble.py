"""Build an offline installation guide and a complete download from known artifacts."""
import hashlib
from pathlib import Path
from string import Template
import sys
import tomllib
import zipfile


def digest(path):
    with path.open("rb") as f:
        return f"{hashlib.file_digest(f, 'sha256').hexdigest()}  {path.name}\n"


version=tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
base=f"raydesk-{version}"
dist=Path(sys.argv[1]) if len(sys.argv)>1 else Path("dist")
assets=dict(windows=f"{base}-windows-x86_64.zip", portable=f"{base}-debian12-amd64-openh264.tar.gz",
            services=f"{base}-services-linux-amd64.tar.gz", tests=f"{base}-tests.zip", report=f"{base}-report.html")
for suite in (12,13):
    assets[f"linux{suite}"]=f"{base}-debian{suite}-amd64.tar.gz"
    for label,binary in [("app","raydesk"),("host","raydesk-host"),("server","raydesk-server")]:
        assets[f"{label}{suite}"]=f"{binary}_{version}-1~deb{suite}_amd64.deb"

sizes={f"{key}_size":f"{(dist/path).stat().st_size/1048576:.1f} MiB" for key,path in assets.items()}
art={name:Path(f"web/{name}.svg").read_text() for name in ("logo","desks")}
html=Template(Path("deploy/guide.html").read_text()).substitute(version=version,**art,**assets,**sizes)
(dist/"index.html").write_text(html)
names=sorted([*assets.values(),"index.html"])
(dist/"SHA256SUMS").write_text("".join(digest(dist/name) for name in names))

# Packages are already compressed. Include only the files in this version's manifest.
archive=dist/f"{base}-all.zip"
with zipfile.ZipFile(archive,"w") as out:
    for name in [*names,"SHA256SUMS"]:
        out.write(dist/name,f"{base}/{name}")
Path(str(archive)+".sha256").write_text(digest(archive))
print(f"Open {dist/'index.html'} or distribute {archive}")
