#!/bin/sh
set -eu
# A private D-Bus session, compositor and HOME. Never use an existing desktop.
export HOME=$(mktemp -d)
export XDG_RUNTIME_DIR="$HOME/run" XDG_CONFIG_HOME="$HOME/config"
mkdir -m 700 "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME"
mkdir -p target/qa "$XDG_CONFIG_HOME/xdg-desktop-portal"
desktop=$1
mode=${2:-host}
geometry=1024x768
if [ "$mode" = --native ]; then geometry=1200x820; fi
if [ "$mode" = --perf ]; then
    shift 2
    geometry=$VIDEO_SIZE
    export WALLPAPER="$HOME/pattern"
    target/qa/motion --background > "$WALLPAPER"
fi
pipewire >"target/qa/$desktop-pipewire.log" 2>&1 &
pw=$!
i=0
while ! test -S "$XDG_RUNTIME_DIR/pipewire-0"; do
    i=$((i+1))
    if [ "$i" -gt 100 ] || ! kill -0 "$pw"; then cat "target/qa/$desktop-pipewire.log";exit 1;fi
    sleep .05
done
wireplumber >"target/qa/$desktop-wireplumber.log" 2>&1 &
wp=$!
case "$desktop" in
    kde)
        printf '[preferred]\ndefault=kde\n' >"$XDG_CONFIG_HOME/xdg-desktop-portal/portals.conf"
        export QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1
        mkdir -p "$XDG_CONFIG_HOME/menus"
        printf "<Menu><Name>Applications</Name><DefaultAppDirs/><Include><All/></Include></Menu>" >"$XDG_CONFIG_HOME/menus/applications.menu"
        kbuildsycoca6 --noincremental
        # Run KWin without the optional capabilities of the distribution binary.
        cp /usr/bin/kwin_wayland "$HOME/kwin_wayland"
        launch_kwin() {
            if [ "$mode" = --native ]; then set -- --x11-display "$DISPLAY"; else set -- --virtual; fi
            exec "$HOME/kwin_wayland" "$@" --socket wayland-0 --width "${geometry%x*}" --height "${geometry#*x}"
        }
        launch_kwin >target/qa/kde.log 2>&1 &
        compositor=$!
        export XDG_CURRENT_DESKTOP=KDE KDE_FULL_SESSION=true KDE_SESSION_VERSION=6 QT_QPA_PLATFORM=wayland
        dbus-update-activation-environment QT_LINUX_ACCESSIBILITY_ALWAYS_ON KDE_FULL_SESSION KDE_SESSION_VERSION QT_QPA_PLATFORM
        ;;
    gnome)
        printf '[preferred]\ndefault=gnome;gtk\n' >"$XDG_CONFIG_HOME/xdg-desktop-portal/portals.conf"
        export DBUS_SYSTEM_BUS_ADDRESS=$(dbus-daemon --session --fork --print-address)
        dbus-update-activation-environment DBUS_SYSTEM_BUS_ADDRESS
        export NO_AT_BRIDGE=1 XDG_CURRENT_DESKTOP=GNOME XDG_SESSION_TYPE=wayland
        spec=$geometry
        if [ "$mode" = --perf ]; then spec="$geometry@${SOURCE_HZ}"; fi
        MUTTER_DEBUG_DUMMY_MODE_SPECS="$spec" gnome-shell --wayland --nested --sm-disable \
            --wayland-display wayland-0 >target/qa/gnome.log 2>&1 &
        compositor=$!
        ;;
    *) exit 2 ;;
esac
trap 'kill "$compositor" "$wp" "$pw" 2>/dev/null || true' EXIT
export WAYLAND_DISPLAY=wayland-0 XDG_SESSION_TYPE=wayland
i=0
while ! test -S "$XDG_RUNTIME_DIR/wayland-0"; do
    i=$((i+1))
    if [ "$i" -gt 160 ] || ! kill -0 "$compositor"; then cat "target/qa/$desktop.log";exit 1;fi
    sleep .05
done
dbus-update-activation-environment DISPLAY XDG_RUNTIME_DIR WAYLAND_DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE HOME XDG_CONFIG_HOME
if [ "$desktop" = kde ]; then
    /usr/libexec/at-spi-bus-launcher --launch-immediately >target/qa/access.log 2>&1 &
fi
/usr/libexec/xdg-desktop-portal --replace >"target/qa/$desktop-portal.log" 2>&1 &
sleep 1
wayland-info >"target/qa/$desktop-protocols.txt"
export TEST_DISPLAY="$DISPLAY" PORTAL_TEST_DESKTOP=$XDG_CURRENT_DESKTOP PORTAL_TEST_SIZE=$geometry
if [ "$mode" = --perf ]; then
    export PORTAL_SOURCE=$WAYLAND_DISPLAY
    unset WAYLAND_DISPLAY XDG_SESSION_TYPE XDG_CURRENT_DESKTOP
    python -u tests/perf.py "$@"
    exit
fi
unset DISPLAY
# GNOME starts Xwayland as soon as a program asks for it.
if [ "$desktop" = gnome ]; then
    xauth merge "$XDG_RUNTIME_DIR"/.mutter-Xwaylandauth.*
    export DISPLAY=$(sed -n 's/.*public X11 display \(:[0-9]*\).*/\1/p' target/qa/gnome.log)
fi
if [ "$mode" = --native ]; then
    export OUTER_DISPLAY=$TEST_DISPLAY
    python -u tests/native_wayland.py
else
    python -u tests/portals.py
fi
