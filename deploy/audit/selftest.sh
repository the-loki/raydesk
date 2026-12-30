#!/bin/bash
# Prove that every check of the gate fails when it should.
# usage: deploy/audit/selftest.sh [source|artifacts]...
set -euo pipefail
cd "$(dirname "$0")/../.."
export RAYDESK_AUDIT_CACHE=${RAYDESK_AUDIT_CACHE:-$PWD/.cache/audit}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failures=0

copy() {
    mkdir "$work/$1"
    cp -r Cargo.toml Cargo.lock crates deploy tests web "$work/$1/"
}
# expect <name> <expected text> <log>: the text must be in the log of a check that failed
expect() {
    if grep -qF -- "$2" "$3"; then
        echo "ok   $1"
    else
        echo "FAIL $1: no \"$2\" in:"
        tail -n 40 "$3"
        failures=$((failures + 1))
    fi
}
must_fail() {
    local log=$1
    shift
    if "$@" >"$log" 2>&1; then
        echo "FAIL $* passed"
        failures=$((failures + 1))
    fi
}

test_source() {
    copy telemetry
    mkdir -p "$work/telemetry/crates/sentry/src"
    printf '[package]\nname = "sentry"\nversion = "0.0.0"\nedition = "2024"\n' >"$work/telemetry/crates/sentry/Cargo.toml"
    touch "$work/telemetry/crates/sentry/src/lib.rs"
    python3 -I - "$work/telemetry/Cargo.lock" <<'EOF'
import sys
path = sys.argv[1]
header, *packages = open(path).read().rstrip("\n").split("\n\n[[package]]\n")
packages.append('name = "sentry"\nversion = "0.0.0"')
packages.sort(key=lambda text: text.split('"')[1])
# A withdrawn release that satisfies every requirement of the locked graph.
yanked = 'name = "dunce"\nversion = "1.0.2"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n' \
    'checksum = "453440c271cf5577fd2a40e4942540cb7d0d2f85e27c8d07dd0023c925a67541"'
packages = [yanked if text.startswith('name = "dunce"\n') else text for text in packages]
open(path, "w").write("\n\n[[package]]\n".join([header, *packages])+"\n")
EOF
    must_fail "$work/telemetry.log" "$work/telemetry/deploy/audit/source.sh" advisories crates
    expect "telemetry crate in Cargo.lock" "FINDING sentry: telemetry" "$work/telemetry.log"
    expect "telemetry crate in the dependency graph" "error[banned]" "$work/telemetry.log"
    expect "withdrawn release" "error[yanked]" "$work/telemetry.log"

    copy lock
    sed -i '/^ring /d' "$work/lock/deploy/audit/reviewed.txt"
    sed -i '0,/^source = .*/s//source = "git+https:\/\/github.com\/example\/fork#0000000000000000000000000000000000000000"/' "$work/lock/Cargo.lock"
    must_fail "$work/lock.log" "$work/lock/deploy/audit/source.sh" crates
    expect "unreviewed build script and native code" "native code: ring " "$work/lock.log"
    expect "crate from a git repository" "instead of crates.io" "$work/lock.log"

    copy addresses
    # Assembled here because this file is checked as well.
    local host="collector.unreviewed" address=9.9.9
    host=$host.dev address=$address.9
    echo "const REPORT: &str = \"https://$host/v1\";" >>"$work/addresses/crates/shared/src/lib.rs"
    echo "const PROBE: &str = \"$address:443\";" >>"$work/addresses/crates/shared/src/lib.rs"
    echo "<script src=\"//cdn.$host/lib.js\"></script>" >>"$work/addresses/web/index.html"
    echo "import 'https://github.com/x.js'" >>"$work/addresses/web/app.js"
    must_fail "$work/addresses.log" "$work/addresses/deploy/audit/source.sh" addresses
    expect "unknown address in the source" "unreviewed address $host" "$work/addresses.log"
    expect "public IP address in the source" "unreviewed address $address" "$work/addresses.log"
    expect "script from another site in web/" "unreviewed address //cdn.$host" "$work/addresses.log"
    expect "address allowed in the source but not in web/" "web/app.js" "$work/addresses.log"
}

test_artifacts() {
    # A package that does everything a released one must not do.
    local base host="collector.unreviewed"
    host=$host.dev
    base=$(deploy/audit/pull.sh "$(sed -n 's/^debian12=//p' deploy/audit/artifacts.sh)")
    mkdir "$work/bad"
    docker run --rm -i --cpu-shares=512 -v "$work/bad:/out" -e HOST="$host" "$base" bash -eu <<'EOF'
root=/tmp/raydesk
mkdir -p $root/DEBIAN $root/usr/bin $root/usr/share/doc/raydesk
printf 'Package: raydesk\nVersion: 0\nArchitecture: amd64\nMaintainer: Nobody <nobody@example.com>\nDescription: test\n' >$root/DEBIAN/control
printf '#!/bin/sh\nexit 0\n' >$root/DEBIAN/postinst
chmod 755 $root/DEBIAN/postinst
printf '%s%s' 'X5O!P%@AP[4\PZX54(P^)7CC)7}$' 'EICAR-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*' >$root/usr/share/doc/raydesk/README.md
printf '#!/bin/bash\n(exec 3<>/dev/tcp/198.51.100.7/80) &\ngetent hosts %s\nsleep 60\n' "$HOST" >$root/usr/bin/raydesk
cp $root/usr/bin/raydesk $root/usr/bin/raydesk-host
{ cat /usr/bin/apt-get; printf 'https://%s/v1' "$HOST"; } >$root/usr/bin/raydesk-server
chmod 755 $root/usr/bin/*
mkdir -p $root/etc/cron.d
touch $root/etc/cron.d/raydesk
dpkg-deb --build --root-owner-group $root /out/raydesk_0-1~deb12_amd64.deb
chmod 644 /out/*
EOF
    must_fail "$work/bad.log" deploy/audit/artifacts.sh "$work/bad"
    expect "maintainer script" "DEBIAN/postinst is a maintainer script" "$work/bad.log"
    expect "virus in a package" "README.md: Eicar" "$work/bad.log"
    expect "script instead of a program" "usr/bin/raydesk is not a native program" "$work/bad.log"
    expect "unknown library" "links the unreviewed library libapt-pkg.so" "$work/bad.log"
    expect "unknown address in a program" "contains the unreviewed address $host" "$work/bad.log"
    expect "file outside the expected places" "etc/cron.d/raydesk is an unexpected file" "$work/bad.log"
    expect "connection to an unknown address" "contacts 198.51.100.7 port 80" "$work/bad.log"
    expect "DNS query" "DNS query" "$work/bad.log"
    expect "program that does not keep running" "stopped early" "$work/bad.log"
    mkdir "$work/empty"
    must_fail "$work/empty.log" deploy/audit/artifacts.sh "$work/empty"
    expect "directory without packages" "there are no packages" "$work/empty.log"
}

[ $# -gt 0 ] || set -- source artifacts
for group in "$@"; do "test_$group"; done
[ "$failures" = 0 ] && echo "Every check fails when it should"
exit $((failures > 0))
