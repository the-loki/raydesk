#!/bin/sh
# Run the production TLS and relay checks from a fresh extraction.
set -eu
cd "$(dirname "$0")/.."
version=$(./dev python deploy/package.py version)
name="raydesk-$version-services-linux-amd64"
dir="target/qa/stack-$$"
trap './dev rm -rf "$dir"' EXIT
./dev mkdir -p "$dir"
./dev tar -xzf "dist/$name.tar.gz" -C "$dir"
docker image load -i "$dir/$name/images.tar"
RAYDESK_COMPOSE="$dir/$name/deploy/compose.yml" tests/deploy.sh
