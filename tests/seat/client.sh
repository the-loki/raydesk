#!/bin/sh
# The only program of the desktop: it runs the command of the test.
out=/src/target/seat/out
{
    if [ -n "${WAYLAND_DISPLAY:-}" ]; then
        dbus-update-activation-environment --systemd WAYLAND_DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE \
            QT_QPA_PLATFORM KDE_FULL_SESSION KDE_SESSION_VERSION QT_LINUX_ACCESSIBILITY_ALWAYS_ON
        [ "$XDG_CURRENT_DESKTOP" = sway ] || timeout 20 systemctl --user restart xdg-desktop-portal
    fi
    [ "$XDG_CURRENT_DESKTOP" != KDE ] || /usr/libexec/at-spi-bus-launcher --launch-immediately &
} >"$out/client.log" 2>&1
sleep 1
sh "$out/command" >"$out/log" 2>&1
echo $? >"$out/code"
# What was written has to be outside before the machine is switched off.
sync
mv "$out/code" "$out/result"
