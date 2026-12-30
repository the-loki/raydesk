"""Check the offline archive before a private Compose installation."""
import json
from pathlib import Path
import shutil
import subprocess as sp
import tarfile
import tempfile
import tomllib

version = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
name = f"raydesk-{version}-services-linux-amd64"
with tempfile.TemporaryDirectory() as tmp, tarfile.open(Path("dist")/f"{name}.tar.gz") as archive:
    files = ["images.tar", "README.md", "LICENSE", "THIRD-PARTY.txt", "deploy/compose.yml", "deploy/init.sh",
             "deploy/.env.example", "docs/start.md"]
    assert sorted(archive.getnames()) == sorted(f"{name}/{file}" for file in files)
    assert all(m.isfile() for m in archive.getmembers())
    directory = Path(tmp)/name
    for file in files:
        path = directory/file
        path.parent.mkdir(parents=True, exist_ok=True)
        entry = archive.getmember(f"{name}/{file}")
        with archive.extractfile(entry) as src, path.open("wb") as out:
            shutil.copyfileobj(src,out)
        path.chmod(entry.mode & 0o777)
    compose = (directory/"deploy/compose.yml").read_text()
    assert "build:" not in compose and "pull_policy: never" in compose
    tags = {f"raydesk-{app}:{version}" for app in ["edge","server"]}
    images_in_compose = {line.strip().removeprefix("image: ") for line in compose.splitlines() if line.strip().startswith("image: ")}
    assert images_in_compose == tags, images_in_compose
    for tag in tags:
        assert f"image: {tag}\n" in compose
    with tarfile.open(directory/"images.tar") as images:
        manifest = json.load(images.extractfile("manifest.json"))
        assert {tag for image in manifest for tag in image["RepoTags"]} == tags
        for image in manifest:
            config = json.load(images.extractfile(image["Config"]))
            assert config["os"] == "linux" and config["architecture"] == "amd64"
            assert config["config"]["User"].split(":")[0] in ["65532", "nonroot"]
            assert all(images.getmember(layer).isfile() for layer in image["Layers"])
    sp.run(["deploy/init.sh", "desk.example.org", "203.0.113.5"], cwd=directory, check=True)
    assert (directory/"deploy/.env").stat().st_mode & 0o777 == 0o600
    assert (directory/"LICENSE").read_bytes() == Path("LICENSE").read_bytes()
    terms = (directory/"THIRD-PARTY.txt").read_text()
    assert "axum " in terms and "gpui 0." not in terms and "webrtc 0." not in terms
    print("Offline images, non-root users, notices, Compose and setup passed.")
