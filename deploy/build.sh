#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
for component in edge turn server; do
    docker build ${RAYDESK_CPUSET:+--cpuset-cpus="$RAYDESK_CPUSET"} -t "raydesk-$component" -f "deploy/$component.Dockerfile" .
done
