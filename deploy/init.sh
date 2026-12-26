#!/bin/sh
# Generate the configuration beside this script. Never overwrite existing secrets.
set -euC
cd "$(dirname "$0")"
if [ -e .env ] || [ -L .env ]; then
    echo "Existing .env left untouched." >&2
    exit 1
fi
if [ "$#" != 2 ]; then
    echo "Usage: deploy/init.sh desk.example.org 203.0.113.5" >&2
    exit 2
fi
export LC_ALL=C
case "$1" in
    ''|*[!a-zA-Z0-9.-]*|[.-]*|*[-.]|*..*|*.-*|*-.*)
        echo "Expected a DNS name without a URL scheme, port or path." >&2
        exit 2 ;;
esac
case "$2" in
    ''|*[!0-9.]*) echo "Expected the public IPv4 address of the relay." >&2; exit 2 ;;
esac
printf '%s\n' "$2" | awk -F . 'NF!=4 {exit 1} {for(i=1;i<=4;i++) if ($i=="" || length($i)>3 || $i+0>255 || $i~/^0[0-9]/) exit 1}' || {
    echo "Invalid IPv4 address." >&2
    exit 2
}
umask 077
signup=$(openssl rand -hex 32)
secret=$(openssl rand -hex 32)
printf '%s\n' "RAYDESK_DOMAIN=$1" "RAYDESK_TURN_IP=$2" \
    "RAYDESK_SIGNUP_KEY=$signup" "RAYDESK_TURN_SECRET=$secret" \
    'RAYDESK_RELAY_ONLY=0' >.env
echo "Created .env. Keep it private."
