#!/bin/sh
set -eu
export HOME="$(mktemp -d)"
export XDG_RUNTIME_DIR=$HOME/run XDG_CONFIG_HOME=$HOME/config XDG_CACHE_HOME=$HOME/cache XDG_DATA_HOME=$HOME/data
mkdir -m700 "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" "$XDG_DATA_HOME"
export XDG_SESSION_TYPE=x11
case "$1" in
    xfce)
        export XDG_CURRENT_DESKTOP=XFCE
        channel=$XDG_CONFIG_HOME/xfce4/xfconf/xfce-perchannel-xml
        mkdir -p "$channel"
        cp /etc/xdg/xfce4/panel/default.xml "$channel/xfce4-panel.xml"
        ;;
    mate) export XDG_CURRENT_DESKTOP=MATE ;;
    *) exit 2 ;;
esac
exec xvfb-run -a -s "-screen 0 1280x900x24" dbus-run-session -- python -u tests/x11.py "$@"
