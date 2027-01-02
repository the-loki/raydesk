"""Checks of the release gate. They only read files and never run what they inspect."""
import fnmatch
import hashlib
import io
import ipaddress
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import re
import subprocess as sp
import sys
import tarfile
import tomllib
import zipfile

HERE = Path(__file__).resolve().parent
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
NATIVE = (b"\x7fELF", b"MZ", b"!<arch>\n", b"\0asm", b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe", b"BC\xc0\xde", b"DXBC")
NATIVE_NAMES = (".so", ".dll", ".dylib", ".lib", ".a", ".exe", ".o", ".obj", ".wasm")
findings = []


def finding(text):
    findings.append(text)


def table(name, columns):
    """Rows of a reviewed list. The last column is the reason and may not be empty."""
    rows = []
    for line in (HERE/name).read_text().splitlines():
        if line and not line.startswith("#"):
            row = line.split(None, columns-1)
            if len(row) != columns:
                sys.exit(f"{name}: expected {columns} columns in: {line}")
            rows.append(row)
    return rows


# Crates in Cargo.lock

def inspect(package, cache):
    """What the crate runs at build time and which native code it brings along."""
    data = next((f.read_bytes() for f in cache.glob(f'*/{package["name"]}-{package["version"]}.crate')), b"")
    if hashlib.sha256(data).hexdigest() != package["checksum"]:
        return None
    kinds = set()
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        for member in archive:
            path = member.name.partition("/")[2]
            if member.isfile():
                head = archive.extractfile(member).read(8)
                if head.startswith(NATIVE) or path.endswith(NATIVE_NAMES):
                    kinds.add("prebuilt")
            if path == "build.rs":
                kinds.add("build")
            if path == "Cargo.toml":
                manifest = tomllib.loads(archive.extractfile(member).read().decode())
    build, lib = manifest["package"].get("build"), manifest.get("lib", {})
    if build:
        kinds.add("build")
    elif build is False:
        kinds.discard("build")
    if lib.get("proc-macro") or lib.get("proc_macro"):
        kinds.add("macro")
    return ",".join(sorted(kinds))


def crates(root, cache):
    banned = [entry["crate"] for entry in tomllib.loads((HERE/"deny.toml").read_text())["bans"]["deny"]]
    external = []
    for package in tomllib.loads((root/"Cargo.lock").read_text())["package"]:
        name = package["name"]
        if any(re.fullmatch(re.escape(ban)+r"([-_].*)?", name) for ban in banned):
            finding(f"{name}: telemetry, crash reporting, self-update, autostart and key logging crates are not allowed")
        if "source" not in package:
            continue
        if package["source"] != CRATES_IO or "checksum" not in package:
            finding(f'{name}: comes from {package["source"]} instead of crates.io')
        else:
            external.append(package)
    with ThreadPoolExecutor(12) as pool:
        kinds = list(pool.map(lambda package: inspect(package, cache), external))
    present = {}
    for package, kind in zip(external, kinds):
        if kind is None:
            finding(f'{package["name"]} {package["version"]}: no crate file with the checksum in Cargo.lock')
        elif kind:
            present[package["name"], package["version"]] = kind
    known = {(name, version): kind for name, version, kind, _ in table("reviewed.txt", 4)}
    for (name, version), kind in present.items():
        if known.get((name, version)) != kind:
            finding(f"unreviewed crate that runs code at build time or bundles native code: {name} {version} {kind}")
    for name, version in known.keys()-present.keys():
        finding(f"reviewed.txt lists {name} {version}, which Cargo.lock no longer needs reviewed")
    print(f"{len(external)} crates from crates.io, {len(present)} of them reviewed for build-time or native code")


# Addresses in source and binaries

URL = re.compile(r"\b(?:https?|wss?|ftp|mqtts?|stuns?|turns?)://?([a-z0-9][a-z0-9._-]*)", re.I)
HOST_PORT = re.compile(r"[\"'`]([a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,}):\d{2,5}[\"'`]", re.I)
IPV4 = re.compile(r"(?<![\w.])(\d{1,3}(?:\.\d{1,3}){3})(?![\d.])")
RESERVED = re.compile(r"(^|\.)(localhost|example|example\.(com|net|org)|invalid|test|local|internal)$")


def public(address):
    try:
        return ipaddress.ip_address(address).is_global
    except ValueError:
        return False


def allowed(host, hosts):
    """Binaries store literals back to back and in pieces, so letters without a dot may follow a known host."""
    host = host.lower()
    if IPV4.fullmatch(host):
        return not public(host) or host in hosts
    if "." not in host.rstrip(".-_") or RESERVED.search(host.rstrip(".-_")):
        return True
    return any(host.startswith(known) and "." not in host[len(known):].rstrip(".-_") for known in hosts)


def reviewed(kind):
    return {value for row, value, _ in table("allowed.txt", 3) if row == kind}


def addresses(root):
    for folder in ("crates", "web", "locales", "deploy", "tests", ".github"):
        hosts = reviewed("web" if folder == "web" else "source")
        for file in sorted((root/folder).rglob("*")):
            if not file.is_file() or "__pycache__" in file.parts or file.name == "allowed.txt":
                continue
            try:
                lines = file.read_text().splitlines()
            except UnicodeDecodeError:
                continue
            for number, line in enumerate(lines, 1):
                used = {h.lower() for h in URL.findall(line)+HOST_PORT.findall(line)}
                used = {h for h in used if "." in h and not RESERVED.search(h) and not IPV4.fullmatch(h)}
                used |= {a for a in IPV4.findall(line) if public(a)}
                if folder == "web":
                    used |= set(re.findall(r"""(?:src|href|action|url|import|from)\s*[=(]?\s*["']?(//[\w.-]+)""", line))
                for host in sorted(used-hosts):
                    finding(f"{file.relative_to(root)}:{number}: unreviewed address {host}")


# Packages

EXECUTABLES = re.compile(r"(usr/bin|raydesk-[^/]+(/bin)?)/raydesk(-server)?(\.exe)?")
DATA = re.compile(r"""usr/share/(doc|licenses)/raydesk(-server)?/(copyright|LICENSE|README\.md|THIRD-PARTY\.txt)
    |usr/share/applications/raydesk\.desktop|usr/share/icons/hicolor/scalable/apps/raydesk\.svg
    |usr/lib/systemd/user/raydesk\.service|usr/lib/udev/rules\.d/70-raydesk-input\.rules
    |raydesk-[^/]+/(LICENSE|README\.md|THIRD-PARTY\.txt|70-raydesk-input\.rules)
    |DEBIAN/(control|md5sums)|\.(PKGINFO|BUILDINFO|MTREE)""", re.X)


def unpack(package, target):
    target.mkdir(parents=True)
    if package.name.endswith(".deb"):
        sp.run(["dpkg-deb", "--raw-extract", package, target], check=True)
    elif package.name.endswith(".zip"):
        with zipfile.ZipFile(package) as archive:
            archive.extractall(target)
    elif package.name.endswith((".pkg.tar.zst", ".tar.gz")):
        sp.run(["tar", "--extract", "--no-same-owner", "--file", package, "--directory", target], check=True)
    else:
        return False
    return True


def libraries(file, data):
    if data.startswith(b"\x7fELF"):
        text = sp.check_output(["readelf", "--dynamic", "--wide", file], text=True)
        return "elf", {re.sub(r"\.so[.\d]*$", ".so", lib) for lib in re.findall(r"\(NEEDED\).*\[(.+)\]", text)}
    text = sp.check_output(["objdump", "--private-headers", file], text=True)
    return "pe", {lib.lower() for lib in re.findall(r"DLL Name: (\S+)", text)}


def packages(folder, work):
    known = {kind: reviewed(kind) for kind in ("elf", "pe")}
    hosts = reviewed("binary")
    names = sorted(p for p in folder.iterdir() if not fnmatch.fnmatch(p.name, "*SHA256SUMS*"))
    if not names:
        finding("there are no packages to check")
    for package in names:
        root = work/package.name
        if not unpack(package, root):
            finding(f"{package.name}: unknown package type")
            continue
        programs = 0
        for file in sorted(root.rglob("*")):
            path = file.relative_to(root).as_posix()
            where = f"{package.name}: {path}"
            if file.is_symlink() or not (file.is_file() or file.is_dir()):
                finding(f"{where} is neither a file nor a directory")
                continue
            if file.is_dir():
                continue
            mode, data = file.stat().st_mode, file.read_bytes()
            if mode & 0o7000:
                finding(f"{where} has special permission bits")
            if path.startswith("DEBIAN/") and path not in ("DEBIAN/control", "DEBIAN/md5sums") or path == ".INSTALL":
                finding(f"{where} is a maintainer script")
            elif EXECUTABLES.fullmatch(path):
                programs += 1
                if data.startswith((b"\x7fELF", b"MZ")):
                    kind, used = libraries(file, data)
                    for lib in sorted(used):
                        if not any(fnmatch.fnmatchcase(lib, pattern) for pattern in known[kind]):
                            finding(f"{where} links the unreviewed library {lib}")
                else:
                    finding(f"{where} is not a native program")
            elif not DATA.fullmatch(path):
                finding(f"{where} is an unexpected file")
            elif data.startswith((b"\x7fELF", b"MZ", b"#!")) or mode & 0o111:
                finding(f"{where} is executable")
            if EXECUTABLES.fullmatch(path):
                # Windows programs also keep UTF-16 literals.
                text = data.decode("latin1")+"\n"+data.replace(b"\0", b"").decode("latin1")
                used = {h for h in URL.findall(text) if not allowed(h, hosts)}
                used |= {a for a in re.findall(r"(?<![\d.])(\d{1,3}(?:\.\d{1,3}){3}):\d{2,5}", text) if not allowed(a, hosts)}
                for host in sorted(used):
                    finding(f"{where} contains the unreviewed address {host}")
        if not programs:
            finding(f"{package.name}: contains no program")
        print(f"{package.name}: {programs} programs checked")


# System call traces

SEND = re.compile(r"\b(connect|sendto|sendmsg|sendmmsg)\(")
TARGET = re.compile(r"""sin6?_port=htons\((\d+)\).*?(?:inet_addr\("|inet_pton\(AF_INET6,\ ")([^"]+)""", re.X)


# Which server each observed program was given, and whether it must have contacted it.
SERVER = "192.0.2.10:443"
OBSERVED = {"server": (None, False), "server-configured": (None, False), "host": (None, False), "host-configured": (SERVER, True),
            "desktop": (None, False), "desktop-configured": (SERVER, False)}
STATE = re.compile(r"\./(\.cache/.*|\.config/raydesk/machine\.json|(\.config|unpaired)/raydesk/(raydesk\.lock|settings\.json)|(raydesk|configured)\.db(-shm|-wal)?|run/.*)")


def trace(log, server, required):
    """Only the loopback interface, local sockets and the configured server may be reached."""
    reached, lines = False, log.read_text(errors="replace").splitlines()
    # Without a pairing the host has nothing to do and leaves. Everything else keeps running until it is stopped.
    if lines[-1] != "exit 124" and log.name != "host":
        finding(f"{log.name}: stopped early with {lines[-1]}, {log.with_name(log.name+'.log').read_text(errors='replace')[-500:]}")
    for line in lines:
        if "io_uring_setup(" in line:
            finding(f"{log.name}: io_uring hides network use from the trace")
        if program := re.search(r'execve\("([^"]+)".* = 0$', line):
            if Path(program[1]).name not in reviewed("program"):
                finding(f"{log.name}: starts {program[1]}")
        if not SEND.search(line):
            continue
        if family := re.search(r"sa_family=AF_(?!UNIX|LOCAL|NETLINK|INET6?\b|UNSPEC)(\w+)", line):
            finding(f"{log.name}: uses the address family {family[1]}")
        for port, address in TARGET.findall(line):
            ip = ipaddress.ip_address(address)
            ip = getattr(ip, "ipv4_mapped", None) or ip
            if f"{ip}:{port}" == server:
                reached = True
            elif port == "53":
                finding(f"{log.name}: DNS query, {line.strip()[:300]}")
            elif not ip.is_loopback:
                finding(f"{log.name}: contacts {ip} port {port}")
    if required and not reached:
        finding(f"{log.name}: the configured server was never contacted, so the trace proves nothing")


def traces(folder):
    for name, (server, required) in OBSERVED.items():
        trace(folder/name, server, required)
    for file in (folder/"files").read_text().splitlines():
        if not STATE.fullmatch(file):
            finding(f"a program left the unexpected file {file}")
    print(f"{folder.name}: {len(OBSERVED)} programs observed")


def main(command, *args):
    checks = {"crates": crates, "addresses": addresses, "packages": packages, "traces": traces}
    checks[command](*map(Path, args))
    for text in sorted(set(findings)):
        print(f"FINDING {text}")
    sys.exit(bool(findings))


if __name__ == "__main__":
    main(*sys.argv[1:])
