#!/bin/bash
# Build and check the packages for one system from this checkout. They are written to dist/.
set -euo pipefail
cd "$(dirname "$0")/.."
system=${1:-}
export RAYDESK_IMAGE=raydesk-release-$system
linux='cargo fetch --locked --target x86_64-unknown-linux-gnu
    cargo build --release --locked --workspace --bins
    python3 deploy/package.py
    python3 tests/packages.py'
case "$system" in
    12)
        ./dev image --target build
        ;;
    13)
        ./dev image --target build --build-arg BASE=rust:1-trixie@sha256:6b610a3d7898d4531aee71ec90b7ac072f128c323e5719af8ff8a97fd1fbe663
        ;;
    arch)
        docker build --build-arg TEST_UID="$(id -u)" -t "$RAYDESK_IMAGE" -f deploy/arch/Dockerfile .
        linux='cd deploy/arch
    BUILDDIR=/tmp/makepkg PKGDEST=/src/dist PACKAGER="Raydesk Development <raydesk-development@users.noreply.github.com>" makepkg --force
    cd /src
    python3 tests/packages.py'
        ;;
    windows)
        docker build -t "$RAYDESK_IMAGE" -f deploy/windows.Dockerfile .
        exec ./dev sh -ec 'deploy/windows-build.sh
    python3 deploy/package.py windows
    python3 tests/packages.py windows'
        ;;
    *) echo "usage: deploy/packages.sh 12|13|arch|windows" >&2; exit 2 ;;
esac
exec ./dev env CARGO_TARGET_DIR="/src/target/release-$system" sh -ec "$linux"
