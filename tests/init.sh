#!/bin/sh
set -eu
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp deploy/init.sh "$tmp/"
cd "$tmp"
for host in 'bad host' 'https://desk.local' '-x' 'bad.example#oops' '' 'desk/path'; do
    if ./init.sh "$host" 203.0.113.5 2>/dev/null; then exit 1; fi
done
for addr in '' '10.0.0' '10.0.1.2:443' '10.1.2.300'; do
    if ./init.sh desk.example.org "$addr" 2>/dev/null; then exit 1; fi
done
test ! -e .env
./init.sh desk.example.org 203.0.113.5
test "$(stat -c %a .env)" = 600
grep -q '^RAYDESK_DOMAIN=desk.example.org$' .env
grep -q '^RAYDESK_TURN_IP=203.0.113.5$' .env
test "$(grep -Ec '^RAYDESK_(TURN_SECRET|SIGNUP_KEY)=[a-f0-9]{64}$' .env)" = 2
test "$(grep -E 'SECRET|KEY' .env|cut -d= -f2|sort -u|wc -l)" = 2
cp .env original
if ./init.sh other.example.org 203.0.113.6 2>/dev/null; then exit 1; fi
cmp .env original
echo "Independent credentials, private permissions and existing configuration passed."
