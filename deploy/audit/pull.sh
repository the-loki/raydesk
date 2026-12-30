#!/bin/bash
# Print a reference to an official image that is available here, pulling it from the first registry that answers.
# usage: deploy/audit/pull.sh <name:tag@digest>
set -euo pipefail
registries=(docker.io/library public.ecr.aws/docker/library)
try() {
    for registry in "${registries[@]}"; do
        if docker "$@" "$registry/$image" >/dev/null; then
            echo "$registry/$image"
            exit
        fi
    done
}
image=$1
try image inspect 2>/dev/null
for attempt in 1 2 3 4; do
    try pull --quiet
    sleep $((attempt * 10))
done
exit 1
