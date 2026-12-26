#!/bin/bash
# Build the three runtime images and assemble the offline archive in Docker.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ ${1:-} != --no-build ]]; then deploy/build.sh; fi
version=$(./dev python deploy/package.py version)
images=()
for service in server edge turn; do
    tag="raydesk-$service:$version"
    docker image tag "raydesk-$service:latest" "$tag"
    images+=("$tag")
done
docker image save "${images[@]}" | ./dev python deploy/package.py services
./dev python tests/services.py
