#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
suite=${1:-12}
recipe=tests/packages.Dockerfile
out=target/qa/debian$suite
package="*~deb${suite}_amd64.deb"
case "$suite" in
    12) base=python:3.10-slim-bookworm@sha256:5be5aaecb962a41567bc8041f1e9e3432cb085b037fe057f9a562630b2e4b370 ;;
    13) base=python:3.12-slim-trixie@sha256:df5f432ededef71dda688441d1e57f631b2427541ac6cce5cf65da41745d3f76 ;;
    arch)
        base=archlinux:base@sha256:2ae190ae22928877ca9c8c3b6f4843db3462597fea2c376958402e05715f731c
        recipe=tests/packages-arch.Dockerfile
        out=target/qa/arch
        package="*.pkg.tar.zst"
        ;;
    *) echo "Expected Debian version 12 or 13, or arch" >&2; exit 2 ;;
esac
if [ $# -gt 0 ]; then shift; fi
image=raydesk-packages-$suite
if [ "${1:-}" = --portable ]; then
    image=$image-portable
    package="*-debian12-amd64-openh264.tar.gz"
    shift
fi
docker build ${RAYDESK_CPUSET:+--cpuset-cpus="$RAYDESK_CPUSET"} --build-arg BASE="$base" --build-arg DEB="$suite" --build-arg PACKAGE="$package" --build-arg TEST_UID="$(id -u)" \
    -t "$image" "$@" -f - dist < "$recipe"
mkdir -p "$out"
# ICE needs a non-loopback candidate. Keep the test network private.
network=raydesk-package-$$
docker network create --internal "$network" >/dev/null
trap 'docker network rm "$network" >/dev/null' EXIT
docker run ${RAYDESK_CPUSET:+--cpuset-cpus="$RAYDESK_CPUSET"} --rm --init --shm-size=1g --network "$network" \
    -v "$PWD/tests:/src/tests:ro" -v "$PWD/$out:/src/target/qa" "$image"
