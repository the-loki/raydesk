"""Verify package contents against the binaries built by the Linux toolchains."""
import hashlib
import os
from pathlib import Path
import subprocess as sp
import sys
import tarfile
import tempfile
import tomllib
import zipfile

version=tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
dist=Path("dist")
prefix=f"raydesk-{version}"
license=Path("LICENSE").read_bytes()
nvdec=(Path(os.getenv("RAYDESK_NVENC_INCLUDE","."))/"dynlink_nvcuvid.h").is_file()


def matches(data, source):
    assert hashlib.sha256(data).digest()==hashlib.sha256(source.read_bytes()).digest(),source


def decoder(data, terms):
    if nvdec:
        assert b"cuvidParseVideoData" in data and b"cuvidMapVideoFrame64" in data
        assert all(header in terms for header in (b"dynlink_cuda.h",b"dynlink_cuviddec.h",b"dynlink_nvcuvid.h"))


def notices(data):
    assert b"webrtc 0." in data and b"gpui 0." in data
    assert b"/src/.cache/" not in data and b"Apache License" in data


def installed(root, app, bins, terms):
    """Check the files that one Debian or Arch package puts on the system."""
    assert not any(root.rglob("*.wants"))
    binary=root/"usr"/"bin"/app
    assert binary.stat().st_mode & 0o111
    matches(binary.read_bytes(),bins/app)
    links=sp.check_output(["ldd",binary],text=True)
    assert all(name not in links for name in ("not found","libnvcuvid","libcuda.so"))
    assert (root/"usr/share/doc"/app/"README.md").read_bytes()==Path("docs/start.md").read_bytes()
    assert b"/src/.cache/" not in terms and b"Apache License" in terms
    assert (b"gpui 0." in terms) == (app=="raydesk")
    assert (b"webrtc 0." in terms) == (app!="raydesk-server")
    assert b"openh264-sys2" not in terms
    if app=="raydesk":
        decoder(binary.read_bytes(),terms)
        assert (root/"usr/share/applications/raydesk.desktop").exists()
        assert (root/"usr/share/icons/hicolor/scalable/apps/raydesk.svg").exists()
        assert version in sp.check_output([binary,"--version"],text=True)
        unit=root/"usr/lib/systemd/user/raydesk.service"
        assert "ExecStart=/usr/bin/raydesk --tray\n" in unit.read_text()
        rules=root/"usr/lib/udev/rules.d"/Path("deploy/70-raydesk-input.rules").name
        assert rules.read_bytes()==Path("deploy/70-raydesk-input.rules").read_bytes()


if "windows" in sys.argv:
    name=f"{prefix}-windows-x86_64"
    with zipfile.ZipFile(dist/f"{name}.zip") as bundle:
        assert bundle.testzip() is None
        assert set(bundle.namelist())=={name+"/"+item for item in [
            "raydesk.exe","LICENSE","THIRD-PARTY.txt","README.md"]}
        assert bundle.read(f"{name}/LICENSE")==license
        data=bundle.read(f"{name}/raydesk.exe")
        assert data[:2]==b"MZ"
        assert b"NvEncodeAPICreateInstance" in data
        matches(data,Path("target/x86_64-pc-windows-gnu/release/raydesk.exe"))
        terms=bundle.read(f"{name}/THIRD-PARTY.txt")
        notices(terms)
        decoder(data,terms)
        assert b"openh264-sys2" in terms and b"Copyright (c) 2013, Cisco Systems" in terms
        assert b"Copyright (c) 2010-2022 NVIDIA Corporation" in terms
elif Path("/etc/arch-release").exists():
    name="Arch Linux"
    bins=Path(os.getenv("CARGO_TARGET_DIR","target"))/"release"
    for app in ["raydesk","raydesk-server"]:
        package=dist/f"{app}-{version}-1-x86_64.pkg.tar.zst"
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            sp.run(["bsdtar","-xf",package,"-C",root],check=True)
            script={".INSTALL"} if app=="raydesk" else set()
            assert {p.name for p in root.iterdir()}=={".BUILDINFO",".MTREE",".PKGINFO","usr"}|script
            info=(root/".PKGINFO").read_text()
            assert f"pkgname = {app}\n" in info and "depend = glibc\n" in info
            # The recorded library version stops pacman from pairing the package with another FFmpeg.
            assert ("depend = libavcodec.so=" in info) == (app!="raydesk-server")
            assert "license = MIT\n" in info
            assert ("replaces = raydesk-host\n" in info) == (app=="raydesk")
            assert (root/"usr/share/licenses"/app/"LICENSE").read_bytes()==license
            installed(root,app,bins,(root/"usr/share/licenses"/app/"THIRD-PARTY.txt").read_bytes())
else:
    portable="portable" in sys.argv
    debian=Path("/etc/debian_version").read_text().split(".")[0]
    name=f"{prefix}-debian{debian}-amd64"+("-openh264" if portable else "")
    bins=Path(os.getenv("CARGO_TARGET_DIR","target/portable" if portable else "target"))/"release"
    with tarfile.open(dist/f"{name}.tar.gz") as bundle:
        assert all(m.name.startswith(name+"/") and m.isfile() for m in bundle)
        assert bundle.extractfile(name+"/LICENSE").read()==license
        terms=bundle.extractfile(name+"/THIRD-PARTY.txt").read()
        notices(terms)
        decoder(bundle.extractfile(name+"/bin/raydesk").read(),terms)
        assert (b"openh264-sys2" in terms) == portable
        if portable:
            assert b"Copyright (c) 2013, Cisco Systems" in terms
            assert b"Copyright (c) 2010-2022 NVIDIA Corporation" in terms
        for app in ["raydesk","raydesk-server"]:
            entry=bundle.getmember(f"{name}/bin/{app}")
            assert entry.mode & 0o111
            matches(bundle.extractfile(entry).read(),bins/app)
            if portable:
                links=sp.check_output(["ldd",bins/app],text=True)
                assert not any(s in links for s in ["libavcodec","libswscale","libva","libcuda","libnvidia-encode","libnvcuvid","not found"])
                if app!="raydesk-server":
                    assert b"NvEncodeAPICreateInstance" in (bins/app).read_bytes()
    if portable:
        print("Package integrity and codec dependencies passed",name)
        sys.exit(0)
    for app in ["raydesk","raydesk-server"]:
        package=dist/f"{app}_{version}-1~deb{debian}_amd64.deb"
        info=sp.check_output(["dpkg-deb","--field",package],text=True)
        assert f"Package: {app}\n" in info and "libc6" in info
        assert ("libavcodec" in info) == (app!="raydesk-server")
        assert ("Replaces: raydesk-host\n" in info) == (app=="raydesk")
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            sp.run(["dpkg-deb","--raw-extract",package,root],check=True)
            script={"postinst"} if app=="raydesk" else set()
            assert {p.name for p in (root/"DEBIAN").iterdir()}=={"control"}|script
            terms=(root/"usr/share/doc"/app/"copyright").read_bytes()
            assert terms.startswith(license)
            installed(root,app,bins,terms)
print("Package integrity and metadata passed",name)
