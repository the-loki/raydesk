# The login shell of the virtual machine reads this. It starts a desktop on the first terminal.
if [ "$(tty)" = /dev/tty1 ]; then
    cd /src
    export PATH="/opt/qa/bin:$PATH" LANG=C.UTF-8 NO_AT_BRIDGE=1
    seat=/src/tests/seat out=/src/target/seat/out
    desktop=$(sed -n 's/.*seat.desktop=\([a-z0-9]*\).*/\1/p' /proc/cmdline)
    export PORTAL_TEST_DESKTOP=$(echo "$desktop" | tr a-z A-Z) PORTAL_TEST_SIZE=1024x768
    {
        systemctl --user start pipewire wireplumber
        case "$desktop" in
            x11) xinit "$seat/client.sh" -- /usr/bin/Xorg :0 vt1 -nolisten tcp ;;
            sway)
                export XDG_CURRENT_DESKTOP=sway
                # Like somebody who uses the mouse with the other hand and scrolls as on a phone.
                printf 'default_border none\nfocus_follows_mouse no\nxwayland disable\ninput type:pointer {\naccel_profile flat\nleft_handed enabled\nnatural_scroll enabled\n}\nexec %s\n' \
                    "$seat/client.sh" >/tmp/sway
                sway -c /tmp/sway
                ;;
            kde)
                unset NO_AT_BRIDGE
                export XDG_CURRENT_DESKTOP=KDE KDE_FULL_SESSION=true KDE_SESSION_VERSION=6 QT_QPA_PLATFORM=wayland \
                    QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1
                mkdir -p ~/.config/menus ~/.config/xdg-desktop-portal
                printf '[preferred]\ndefault=kde\n' >~/.config/xdg-desktop-portal/portals.conf
                echo '<Menu><Name>Applications</Name><DefaultAppDirs/><Include><All/></Include></Menu>' >~/.config/menus/applications.menu
                kbuildsycoca6 --noincremental
                kwin_wayland --exit-with-session "$seat/client.sh"
                ;;
            gnome)
                # Its portal only starts within a graphical session.
                export XDG_CURRENT_DESKTOP=GNOME XDG_SESSION_TYPE=wayland
                mkdir -p ~/.config/systemd/user
                printf '[Unit]\nBindsTo=graphical-session.target\nBefore=graphical-session.target\n' >~/.config/systemd/user/seat.target
                dbus-update-activation-environment --systemd XDG_CURRENT_DESKTOP XDG_SESSION_TYPE WAYLAND_DISPLAY=wayland-0
                systemctl --user daemon-reload
                systemctl --user start seat.target
                gsettings set org.gnome.desktop.peripherals.mouse accel-profile flat
                gnome-shell --wayland --display-server &
                sleep 6
                xauth merge "$XDG_RUNTIME_DIR"/.mutter-Xwaylandauth.*
                DISPLAY=:0 WAYLAND_DISPLAY=wayland-0 "$seat/client.sh"
                ;;
        esac
    } >"$out/session.log" 2>&1
    sync
    [ -e "$out/result" ] || echo ended >"$out/result"
fi
