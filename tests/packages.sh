#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
case "${1:-12}" in
    12) base=python:3.10-slim-bookworm ;;
    13) base=python:3.12-slim-trixie ;;
    *) echo "Expected Debian version 12 or 13" >&2; exit 2 ;;
esac
suite=${1:-12}
if [ $# -gt 0 ]; then shift; fi
image=raydesk-packages-$suite
package="*~deb${suite}_amd64.deb"
if [ "${1:-}" = --portable ]; then
    image=$image-portable
    package="*-debian12-amd64-openh264.tar.gz"
    shift
fi
docker build ${RAYDESK_CPUSET:+--cpuset-cpus="$RAYDESK_CPUSET"} --build-arg BASE="$base" --build-arg DEB="$suite" --build-arg PACKAGE="$package" --build-arg TEST_UID="$(id -u)" \
    -t "$image" "$@" -f - dist < tests/packages.Dockerfile
mkdir -p "target/qa/debian$suite"
# ICE needs a non-loopback candidate. Keep the test network private.
network=raydesk-package-$$
docker network create --internal "$network" >/dev/null
trap 'docker network rm "$network" >/dev/null' EXIT
docker run ${RAYDESK_CPUSET:+--cpuset-cpus="$RAYDESK_CPUSET"} --rm --init --shm-size=1g --network "$network" \
    -v "$PWD/tests:/src/tests:ro" -v "$PWD/target/qa/debian$suite:/src/target/qa" "$image"
