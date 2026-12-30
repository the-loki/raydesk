#!/bin/bash
# Check the dependencies and the first-party source. Any finding fails the check.
# usage: deploy/audit/source.sh [advisories|crates|addresses]...
set -euo pipefail
cd "$(dirname "$0")/../.."
image=rust:1-bookworm@sha256:2c873f08f668851095c2df73442a1a3097ba696d5a3ad46b05b52b69cf6b2e19
tool=cargo-deny-0.22.3-x86_64-unknown-linux-musl
tool_sha256=f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c

if [ "${INSIDE_AUDIT:-}" != 1 ]; then
    cache=${RAYDESK_AUDIT_CACHE:-$PWD/.cache/audit}
    mkdir -p "$cache"
    image=$(deploy/audit/pull.sh "$image")
    exec docker run --rm --init --cpu-shares=512 --user "$(id -u):$(id -g)" -v "$PWD:/src:ro" -v "$cache:/cache" \
        -e INSIDE_AUDIT=1 -e HOME=/tmp -e CARGO_HOME=/cache/cargo -e CARGO_NET_RETRY=8 "$image" /src/deploy/audit/source.sh "$@"
fi

deny() { /tmp/bin/cargo-deny --locked --config deploy/audit/deny.toml "$@"; }
advisories() {
    local archive=/cache/$tool.tar.gz
    if ! echo "$tool_sha256  $archive" | sha256sum --check --status 2>/dev/null; then
        curl -fsSL --retry 8 --retry-all-errors -o "$archive" \
            "https://github.com/EmbarkStudios/cargo-deny/releases/download/0.22.3/$tool.tar.gz"
        echo "$tool_sha256  $archive" | sha256sum --check --quiet
    fi
    mkdir /tmp/bin
    tar -xzf "$archive" -C /tmp/bin --strip-components=1 "$tool/cargo-deny"
    # The advisories and the list of yanked versions are refreshed on every run. A failed download fails the check.
    for attempt in 1 2 3 4 5; do
        deny fetch all && break
        [ "$attempt" != 5 ]
        sleep $((attempt * 5))
    done
    deny --offline check --hide-inclusion-graph
}
crates() {
    local fetched=0
    cargo fetch --locked --quiet || fetched=1
    python3 -I deploy/audit/check.py crates . /cache/cargo/registry/cache
    return "$fetched"
}
addresses() { python3 -I deploy/audit/check.py addresses .; }

[ $# -gt 0 ] || set -- advisories crates addresses
declare -A jobs
for check in "$@"; do
    "$check" >"/tmp/$check.log" 2>&1 &
    jobs[$check]=$!
done
failed=0
for check in "$@"; do
    if wait "${jobs[$check]}"; then result=passed; else result=FAILED failed=1; fi
    echo "== $check $result"
    cat "/tmp/$check.log"
done
exit "$failed"
