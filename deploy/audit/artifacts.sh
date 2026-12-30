#!/bin/bash
# Check released packages before anyone installs them. Any finding fails the check.
# usage: deploy/audit/artifacts.sh <directory with .deb, .pkg.tar.zst, .zip and .tar.gz packages>
set -euo pipefail
debian12=public.ecr.aws/docker/library/debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
debian13=public.ecr.aws/docker/library/debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
arch=public.ecr.aws/docker/library/archlinux:base@sha256:2ae190ae22928877ca9c8c3b6f4843db3462597fea2c376958402e05715f731c
observe_seconds=20

# Unpack every package without running it, then look at its files and scan them.
inspect_packages() {
    mkdir -p /tmp/work /cache/clamav
    local failed=0
    python3 -I /audit/check.py packages /packages /tmp/work || failed=1

    echo "DatabaseMirror database.clamav.net" >/tmp/freshclam.conf
    for attempt in 1 2 3 4 5; do
        freshclam --config-file=/tmp/freshclam.conf --datadir=/cache/clamav --stdout --quiet && break
        if [ "$attempt" = 5 ]; then
            echo "FINDING cannot update the virus signatures"
            return 1
        fi
        sleep $((attempt * 10))
    done
    local daily built
    daily=$(ls /cache/clamav/daily.c[lv]d)
    built=$(sigtool --info "$daily" | sed -n 's/^Build time: //p')
    echo "Signatures built on $built"
    if [ $(($(date +%s) - $(date -d "$built" +%s))) -gt $((7 * 86400)) ]; then
        echo "FINDING the virus signatures are older than seven days"
        failed=1
    fi
    # The standard test string sits next to the packages. A scan that misses it proves nothing.
    mkdir /tmp/work/canary
    printf '%s%s' 'X5O!P%@AP[4\PZX54(P^)7CC)7}$' 'EICAR-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*' >/tmp/work/canary/eicar.txt
    clamscan --database=/cache/clamav --recursive --infected --stdout --alert-exceeds-max=yes \
        --max-filesize=1000M --max-scansize=2000M --max-scantime=900000 --max-files=100000 \
        /tmp/work /packages >/tmp/scan.log 2>&1 || true
    sed -nE '/^(Known viruses|Scanned files):/p; s/^Infected files: .*/&, including the test string/p' /tmp/scan.log
    if ! grep -q '^/tmp/work/canary/eicar.txt: .* FOUND$' /tmp/scan.log || ! grep -q '^Scanned files' /tmp/scan.log; then
        echo "FINDING the scanner did not detect the test string"
        failed=1
    fi
    if grep -E 'FOUND$|ERROR|Heuristics' /tmp/scan.log | grep -v '^/tmp/work/canary/' | sed 's/^/FINDING /'; then
        failed=1
    fi
    return "$failed"
}

# Start the installed programs in a network where every address is a dead end and record what they try.
prepare_network() {
    ip link add outside arp off type veth peer name nowhere
    ip address add 198.18.0.2/24 dev outside
    ip link set outside up
    ip link set nowhere up
    ip route add default dev outside
    useradd --uid 1000 --no-create-home --home-dir /home/observer observer
    install -d -o 1000 -g 1000 /home/observer
    install -d -m 1777 /tmp/.X11-unix
    exec setpriv --reuid=1000 --regid=1000 --clear-groups --inh-caps=-all \
        env HOME=/home/observer INSIDE_AUDIT=run_programs "$0"
}
observe() {
    local name=$1 status=0
    shift
    strace --follow-forks --quiet=all --string-limit=200 --trace=%network,execve,io_uring_setup --output="/traces/$name" \
        timeout --signal=INT --kill-after=10 "$observe_seconds" "$@" >"/traces/$name.log" 2>&1 || status=$?
    echo "exit $status" >>"/traces/$name"
}
run_programs() {
    export XDG_RUNTIME_DIR=$HOME/run DISPLAY=:9 VK_ICD_FILENAMES=/dev/null
    export DBUS_SESSION_BUS_ADDRESS=unix:path=$XDG_RUNTIME_DIR/bus
    cd "$HOME"
    mkdir -m 700 run unpaired
    mkdir -p .config/raydesk
    echo '{"server":"https://192.0.2.10","enrollment":{"id":1,"token":"audit","organization":"audit"}}' >.config/raydesk/machine.json
    Xvfb "$DISPLAY" -screen 0 1152x800x24 -nolisten tcp >/tmp/xvfb.log 2>&1 &
    dbus-daemon --session --address="$DBUS_SESSION_BUS_ADDRESS" --nofork >/tmp/dbus.log 2>&1 &
    timeout 30 sh -c 'until [ -S /tmp/.X11-unix/X9 ] && [ -S run/bus ]; do sleep 0.1; done' || {
        echo "FINDING the display or the session bus did not start"
        cat /tmp/xvfb.log /tmp/dbus.log
        return 1
    }

    local runs=()
    observe server raydesk-server & runs+=($!)
    RAYDESK_LISTEN=127.0.0.1:9121 RAYDESK_DB=configured.db RAYDESK_ORIGIN=https://desk.example \
        RAYDESK_RELAY_LISTEN=0.0.0.0:3478 RAYDESK_PUBLIC_IP=192.0.2.1 observe server-configured raydesk-server & runs+=($!)
    XDG_CONFIG_HOME=$HOME/unpaired observe host raydesk-host run --unattended & runs+=($!)
    observe host-configured raydesk-host run --unattended & runs+=($!)
    XDG_CONFIG_HOME=$HOME/unpaired observe desktop raydesk & runs+=($!)
    RAYDESK_SERVER=https://192.0.2.10 observe desktop-configured raydesk & runs+=($!)
    wait "${runs[@]}"
    find . -type f >/traces/files
}

if [ -n "${INSIDE_AUDIT:-}" ]; then
    "$INSIDE_AUDIT"
    exit
fi

if [ $# != 1 ] || [ ! -d "$1" ]; then
    echo "usage: deploy/audit/artifacts.sh <package directory>" >&2
    exit 2
fi
packages=$(cd "$1" && pwd)
cd "$(dirname "$0")"
cache=${RAYDESK_AUDIT_CACHE:-$PWD/../../.cache/audit}
mkdir -p "$cache"
cache=$(cd "$cache" && pwd)
work=$(mktemp -d)
cleanup() {
    cat "$work"/{debian12,debian13,arch}.image 2>/dev/null | xargs -r docker image rm --force >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT

# build <name> <directory>: build an image from <name>.Dockerfile and show the output only when that fails
build() {
    docker build --iidfile "$work/$1.image" -f "$work/$1.Dockerfile" "$2" >"$work/$1.build" 2>&1 || {
        tail -n 40 "$work/$1.build"
        return 1
    }
}
scanner() {
    mkdir "$work/empty"
    printf 'FROM %s\nRUN %s\n' "$debian13" 'apt-get -o Acquire::Retries=5 -qq update && apt-get -o Acquire::Retries=5 -qq install -y \
        --no-install-recommends binutils ca-certificates clamav clamav-freshclam python3 zstd' >"$work/scanner.Dockerfile"
    build scanner "$work/empty"
}
in_scanner() {
    docker run --rm --init --cpu-shares=512 --user "$(id -u):$(id -g)" -e HOME=/tmp \
        -v "$PWD:/audit:ro" -v "$packages:/packages:ro" -v "$cache:/cache" -v "$work/traces:/traces:ro" "$@"
}
static_checks() { in_scanner -e INSIDE_AUDIT=inspect_packages "$(cat "$work/scanner.image")" /audit/artifacts.sh; }

runtime_checks() {
    local system=$1 base=$2 install=$3 context=$work/$1
    mkdir -p "$context" "$work/traces/$system"
    chmod 777 "$work/traces/$system"
    cp "${@:4}" "$context/"
    printf 'FROM %s\nCOPY . /packages/\nRUN %s\n' "$base" "$install" >"$work/$system.Dockerfile"
    build "$system" "$context"
    docker run --rm --init --cpu-shares=512 --shm-size=1g --network none --cap-add NET_ADMIN -e INSIDE_AUDIT=prepare_network \
        -v "$PWD:/audit:ro" -v "$work/traces/$system:/traces" "$(cat "$work/$system.image")" /audit/artifacts.sh
    in_scanner "$(cat "$work/scanner.image")" python3 -I /audit/check.py traces "/traces/$system"
}
apt_install='apt-get -o Acquire::Retries=5 -qq update && DEBIAN_FRONTEND=noninteractive apt-get -o Acquire::Retries=5 -qq install -y \
    --no-install-recommends /packages/*.deb dbus fonts-dejavu-core iproute2 libgl1-mesa-dri strace xvfb'
pacman_install='pacman -Syu --noconfirm --needed dbus iproute2 mesa strace ttf-dejavu xorg-server-xvfb && \
    pacman -U --noconfirm /packages/*.pkg.tar.zst'

mkdir "$work/traces"
scanner
shopt -s nullglob
declare -A jobs
start() {
    local name=$1
    shift
    "$@" >"$work/$name.log" 2>&1 &
    jobs[$name]=$!
}
start packages static_checks
deb12=("$packages"/*~deb12_amd64.deb) deb13=("$packages"/*~deb13_amd64.deb) pkg=("$packages"/*.pkg.tar.zst)
[ ${#deb12[@]} = 0 ] || start debian12 runtime_checks debian12 "$debian12" "$apt_install" "${deb12[@]}"
[ ${#deb13[@]} = 0 ] || start debian13 runtime_checks debian13 "$debian13" "$apt_install" "${deb13[@]}"
[ ${#pkg[@]} = 0 ] || start arch runtime_checks arch "$arch" "$pacman_install" "${pkg[@]}"
failed=0
for name in "${!jobs[@]}"; do
    if wait "${jobs[$name]}"; then result=passed; else result=FAILED failed=1; fi
    echo "== $name $result"
    cat "$work/$name.log"
done
exit "$failed"
