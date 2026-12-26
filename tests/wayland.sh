#!/bin/sh
set -eu
tmp=$(mktemp -d)
export XDG_RUNTIME_DIR="$tmp" XDG_CACHE_HOME="$tmp/cache"
unset WAYLAND_DISPLAY
cat >"$tmp/config" <<'SWAY'
xwayland disable
default_border none
output * mode 800x600
seat seat0 hide_cursor 0
focus_follows_mouse no
SWAY
if test "${1:-}" = --native; then
    sed -i 's/800x600/1040x712/' "$tmp/config"
    export OUTER_DISPLAY=$DISPLAY
fi
WLR_BACKENDS=x11 WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 sway --unsupported-gpu -c "$tmp/config" >"$tmp/sway.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" || true; rm -rf "$tmp"' EXIT
i=0
while ! test -S "$tmp/wayland-1" && ! test -S "$tmp/wayland-0"; do
    i=$((i+1))
    if [ "$i" -gt 100 ] || ! kill -0 "$pid";then cat "$tmp/sway.log";exit 1;fi
    sleep 0.05
done
export WAYLAND_DISPLAY=wayland-1 XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=sway
if ! test -S "$tmp/$WAYLAND_DISPLAY"; then export WAYLAND_DISPLAY=wayland-0;fi
unset DISPLAY
wayland-info > "$tmp/protocols"
grep -E 'screencopy|virtual_keyboard|virtual_pointer|data_control' "$tmp/protocols"
driver=tests/wayland.py
if test "${1:-}" = --native; then
    shift
    driver=tests/native_wayland.py
fi
python -u "$driver" "$@" || { cat "$tmp/sway.log"; exit 1; }
