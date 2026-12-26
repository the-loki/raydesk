#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
mkdir -p target/qa
export TEST_UID=$(id -u) TEST_GID=$(id -g)
export COMPOSE_PROJECT_NAME=raydesk-test-$$
compose_raydesk_test() {
    docker compose -f tests/networks.yml "$@"
}
trap 'compose_raydesk_test down --timeout 1' EXIT
compose_raydesk_test up --abort-on-container-exit --exit-code-from viewer --timeout 1
