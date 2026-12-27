#!/bin/sh
# Verify private TLS, WebSocket signaling, production TURN and persistence.
set -eu
cd "$(dirname "$0")/.."
export COMPOSE_PROJECT_NAME="raydesk-deploy-$$"
export RAYDESK_DOMAIN=desk.internal RAYDESK_TURN_IP=turn RAYDESK_RELAY_ONLY=1
export TEST_UID=$(id -u) TEST_GID=$(id -g)
export RAYDESK_SIGNUP_KEY="$(docker run ${RAYDESK_CPUSET:+--cpuset-cpus="$RAYDESK_CPUSET"} --rm alpine:3.22 sh -c 'head -c32 /dev/urandom|base64')"
export RAYDESK_TURN_SECRET="$(docker run ${RAYDESK_CPUSET:+--cpuset-cpus="$RAYDESK_CPUSET"} --rm alpine:3.22 sh -c 'head -c32 /dev/urandom|base64')"
test_stack() {
    docker compose --project-directory "$PWD/deploy" -f "${RAYDESK_COMPOSE:-deploy/compose.yml}" -f tests/deploy.yml "$@"
}
root="target/qa/ca-${COMPOSE_PROJECT_NAME}.crt"
trap 'if test $? != 0; then test_stack logs --tail=20; fi; test_stack down -v --timeout 1; rm -f "$root"' EXIT
mkdir -p target/qa
test_stack up --no-build -d server edge turn
test_stack exec -T edge sh -ec 'for i in $(seq 20); do
    if test -s /data/caddy/pki/authorities/local/root.crt; then
        cat /data/caddy/pki/authorities/local/root.crt
        exit
    fi
    sleep 0.25
done; exit 1' > "$root"
test_stack up --no-build -d probe
test_stack exec -T probe sh -ec 'for i in $(seq 140); do
    test ! -e /tmp/connected || exit 0
    sleep 0.25
done; exit 1'
test_stack restart server
status=$(docker wait "$(test_stack ps -aq probe)")
test_stack logs probe
test "$status" -eq 0
test_stack run --no-deps --rm probe login
