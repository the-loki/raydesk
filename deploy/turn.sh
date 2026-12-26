#!/bin/sh
set -eu
umask 077
case "$RAYDESK_TURN_SECRET" in
    *[!a-zA-Z0-9+/=_-]*|'') echo "Use a random base64 or hex TURN secret." >&2; exit 1;;
esac
if test "${#RAYDESK_TURN_SECRET}" -lt 32; then
    echo "TURN secret must be at least 32 characters." >&2
    exit 1
fi
case "$RAYDESK_TURN_IP" in
    *[!0-9.]*) echo "TURN needs the publicly reachable IPv4 address." >&2; exit 1;;
esac
local_ip=$(hostname -i | cut -d' ' -f1)
cat > /tmp/turn.conf <<CONF
realm=raydesk
use-auth-secret
static-auth-secret=$RAYDESK_TURN_SECRET
listening-ip=$local_ip
relay-ip=$local_ip
listening-port=3478
min-port=49160
max-port=49223
userdb=/tmp/users.sqlite
pidfile=/tmp/turn.pid
log-file=stdout
no-cli
no-tls
no-dtls
no-tcp-relay
no-multicast-peers
no-software-attribute
no-rfc5780
user-quota=8
total-quota=60
relay-threads=2
denied-peer-ip=0.0.0.0-0.255.255.255
denied-peer-ip=10.0.0.0-10.255.255.255
denied-peer-ip=100.64.0.0-100.127.255.255
denied-peer-ip=127.0.0.0-127.255.255.255
denied-peer-ip=169.254.0.0-169.254.255.255
denied-peer-ip=172.16.0.0-172.31.255.255
denied-peer-ip=192.168.0.0-192.168.255.255
denied-peer-ip=198.18.0.0-198.19.255.255
denied-peer-ip=::1
denied-peer-ip=fc00::-fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff
denied-peer-ip=fe80::-febf:ffff:ffff:ffff:ffff:ffff:ffff:ffff
CONF
if test -n "$RAYDESK_TURN_IP"; then
    echo "external-ip=$RAYDESK_TURN_IP/$local_ip" >> /tmp/turn.conf
else
    echo "allowed-peer-ip=$local_ip" >> /tmp/turn.conf
fi
unset RAYDESK_TURN_SECRET
exec turnserver -c /tmp/turn.conf
