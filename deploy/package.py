"""Run inside the Linux build container, after cargo build --release --locked."""
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tarfile
import tempfile
import tomllib
import zipfile

version = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
dist = Path("dist")
dist.mkdir(exist_ok=True)
apps = {
    "raydesk": "Remote desktop controller and sharing application",
    "raydesk-host": "Command-line desktop sharing host",
    "raydesk-server": "Remote desktop broker and web controller",
}
guide = Path("docs/start.md")


def notices(target, path, portable=False):
    flags = ["--features","raydesk-client/portable-h264"] if portable else []
    metadata = json.loads(sp.check_output(["cargo","metadata","--locked","--offline",
        "--format-version","1","--filter-platform",target,*flags]))
    nodes = {n["id"]:n for n in metadata["resolve"]["nodes"]}
    todo = list(metadata["workspace_members"])
    seen = set()
    while todo:
        key = todo.pop()
        if key in seen:
            continue
        seen.add(key)
        for dep in nodes[key]["deps"]:
            if any(entry["kind"] is None for entry in dep["dep_kinds"]):
                todo.append(dep["pkg"])
    sections = {}
    with path.open("w",encoding="utf-8") as out:
        print("Raydesk | Third-party dependencies and bundled notices",file=out)
        for pkg in metadata["packages"]:
            if pkg["id"] not in seen or not pkg["source"]:
                continue
            name = f'{pkg["name"]} {pkg["version"]}'
            terms = pkg["license"] or "See included license"
            print(f'{name}  {terms}  {pkg["repository"] or ""}',file=out)
            folder = Path(pkg["manifest_path"]).parent
            files = {p for p in folder.iterdir() if p.name.lower().startswith(
                ("copying","license","licence","notice","third-party"))}
            if pkg["license_file"]:
                files.add(folder/pkg["license_file"])
            if pkg["name"] == "openh264-sys2":
                files.add(folder/"upstream/LICENSE")
            for p in sorted(files):
                if not p.is_file() or not p.resolve().is_relative_to(folder):
                    continue
                text = p.read_text(errors="replace").strip()
                sections.setdefault(text,[]).append(name+" / "+p.relative_to(folder).as_posix())
        for text, labels in sections.items():
            print("\n"+"="*72,*labels,"",text,sep="\n",file=out)


def deb(app, binary, suite, work, terms):
    debian = work/"debian"
    root = debian/app
    doc = root/"usr/share/doc"/app
    doc.mkdir(parents=True)
    (debian/"control").touch()
    (root/"DEBIAN").mkdir()
    (root/"usr/bin").mkdir()
    program = root/"usr/bin"/app
    shutil.copy2(binary,program)
    shutil.copyfile(terms,doc/"copyright")
    shutil.copyfile(guide,doc/"README.md")
    dependencies = sp.check_output(["dpkg-shlibdeps","-O",program.relative_to(work)],
                                   cwd=work,text=True).strip().removeprefix("shlibs:Depends=")
    dependencies += ", ca-certificates"
    recommends = ""
    if app=="raydesk":
        applications = root/"usr/share/applications"
        icons = root/"usr/share/icons/hicolor/scalable/apps"
        applications.mkdir(parents=True)
        icons.mkdir(parents=True)
        shutil.copy("deploy/raydesk.desktop",applications)
        shutil.copy("web/logo.svg",icons/"raydesk.svg")
        dependencies += ", libfontconfig1, libwayland-client0, libegl1, libgl1, libvulkan1"
        recommends = "Recommends: fonts-noto-cjk, wl-clipboard, xdg-desktop-portal\n"
    if app=="raydesk-host":
        units = root/"usr/lib/systemd/user"
        units.mkdir(parents=True)
        shutil.copy("deploy/raydesk-host.service",units)
        recommends = "Recommends: xdg-desktop-portal\n"
    release = f"{version}-1~deb{suite}"
    kib = sum((p.stat().st_size+1023)//1024 for p in root.rglob("*") if p.is_file())
    (root/"DEBIAN/control").write_text(
        f"Package: {app}\nVersion: {release}\nArchitecture: amd64\nSection: net\nPriority: optional\n"
        "Maintainer: Raydesk Development <raydesk-development@users.noreply.github.com>\n"
        f"Installed-Size: {kib}\nDepends: {dependencies}\n{recommends}"
        "Homepage: https://github.com/the-loki/raydesk\n"
        f"Description: {apps[app]}\n")
    sp.run(["dpkg-deb","--build","--root-owner-group","-Zxz","-z4",root,
            dist/f"{app}_{release}_amd64.deb"],check=True)


def linux(work, portable=False):
    suite = Path("/etc/debian_version").read_text().split(".")[0]
    if suite not in ("12","13") or os.uname().machine!="x86_64":
        sys.exit("Use the Debian 12 or 13 amd64 build container")
    name = f"raydesk-{version}-debian{suite}-amd64"+("-openh264" if portable else "")
    bins = Path(os.getenv("CARGO_TARGET_DIR","target/portable" if portable else "target"))/"release"
    terms = work/"THIRD-PARTY.txt"
    notices("x86_64-unknown-linux-gnu",terms,portable)
    with tarfile.open(dist/f"{name}.tar.gz","w:gz",compresslevel=6) as bundle:
        for app in apps:
            binary = bins/app
            if not portable:
                deb(app,binary,suite,work,terms)
            bundle.add(binary,f"{name}/bin/{app}")
        bundle.add(guide,f"{name}/README.md")
        bundle.add(terms,f"{name}/{terms.name}")


def windows(work):
    target = "x86_64-pc-windows-gnu"
    name = f"raydesk-{version}-windows-x86_64"
    terms = work/"THIRD-PARTY.txt"
    notices(target,terms)
    with zipfile.ZipFile(dist/f"{name}.zip","w",compression=zipfile.ZIP_DEFLATED) as bundle:
        for app in ("raydesk.exe","raydesk-host.exe"):
            bundle.write(Path("target")/target/"release"/app,f"{name}/{app}")
        bundle.write(guide,f"{name}/README.md")
        bundle.write(terms,f"{name}/{terms.name}")


def services(work):
    name = f"raydesk-{version}-services-linux-amd64"
    images = work/"images.tar"
    with images.open("wb") as out:
        shutil.copyfileobj(sys.stdin.buffer, out)
    with tarfile.open(images) as archive:
        manifest = json.load(archive.extractfile("manifest.json"))
        tags = {tag for image in manifest for tag in image["RepoTags"]}
    compose = Path("deploy/compose.yml").read_text()
    for service in ("server", "edge", "turn"):
        image = f"raydesk-{service}"
        if f"{image}:{version}" not in tags:
            sys.exit(f"Missing {image} in Docker archive")
        compose = compose.replace(f"image: {image}\n", f"image: {image}:{version}\n")
    recipe = work/"compose.yml"
    recipe.write_text(compose)
    terms = work/"THIRD-PARTY.txt"
    notices("x86_64-unknown-linux-gnu",terms)
    with tarfile.open(dist/f"{name}.tar.gz","w:gz",compresslevel=4) as bundle:
        bundle.add(images, f"{name}/images.tar")
        bundle.add(recipe, f"{name}/deploy/compose.yml")
        bundle.add(terms, f"{name}/{terms.name}")
        bundle.add("docs/deploy.md", f"{name}/README.md")
        for filename in ("deploy/init.sh", "deploy/.env.example", guide):
            bundle.add(filename, f"{name}/{filename}", recursive=False)


with tempfile.TemporaryDirectory() as tmp:
    if sys.argv[1:] == ["windows"]:
        windows(Path(tmp))
    elif sys.argv[1:] == ["portable"]:
        linux(Path(tmp),portable=True)
    elif sys.argv[1:] == ["services"]:
        services(Path(tmp))
    elif sys.argv[1:] == ["version"]:
        print(version)
    elif not sys.argv[1:]:
        linux(Path(tmp))
    else:
        sys.exit("usage: python deploy/package.py [portable|windows|services|version]")
