#!/bin/sh
set -eu
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo test --locked -p raydesk-client --test codec viewer_without_a_driver -- --ignored
cargo build --workspace --locked
PYTHONPATH=tests python tests/perf/check_quality.py
PYTHONPATH=tests python tests/perf/check_usage.py
PYTHONPATH=tests python tests/perf/check_report.py
python tests/perf/check_report_ui.py
python tests/delivery.py
python tests/release.py
python -m unittest tests/test_gpui_driver.py
python -u tests/web_modules.py
tests/init.sh
xvfb-run -a cargo test -p raydesk --locked direct_frame_ -- --ignored --test-threads=1
xvfb-run -a -s '-screen 0 800x600x24' cargo test --locked -p raydesk-client --test x11 -- --ignored
xvfb-run -a -s '-screen 0 800x600x24 -extension MIT-SHM' cargo test --locked -p raydesk-client --test x11 -- --ignored
xvfb-run -a -s '-screen 0 800x600x24' cargo test --locked -p raydesk-client --test client -- --ignored
xvfb-run -a -s '-screen 0 1280x800x24' cargo test --locked -p raydesk-client --test screen -- --ignored
xvfb-run -a cargo test --locked -p raydesk-client --test transfer -- --ignored --test-threads=1
xvfb-run -a cargo test --locked -p raydesk-client --lib the_system_tells -- --ignored
xvfb-run -a -s '-screen 0 800x600x24' python -u tests/organizations.py
xvfb-run -a -s '-screen 0 1280x800x24' python -u tests/web_ux.py
xvfb-run -a -s '-screen 0 800x600x24' python -u tests/access.py
xvfb-run -a -s '-screen 0 800x600x24' python -u tests/large_files.py
xvfb-run -a -s '-screen 0 800x600x24' dbus-run-session -- python -u tests/browser_paste.py
VK_ICD_FILENAMES=/dev/null dbus-run-session -- python -u tests/clipboard.py
dbus-run-session -- python -u tests/clipboard.py --web
xvfb-run -a -s '-screen 0 1280x900x24' dbus-run-session -- tests/wayland.sh --capture
xvfb-run -a -s '-screen 0 1280x900x24' dbus-run-session -- tests/wayland.sh
EXPECT_WAYLAND_SHM=1 xvfb-run -a -s '-screen 0 1280x900x24' dbus-run-session -- tests/wayland.sh --native
export XDG_RUNTIME_DIR=$(mktemp -d)
xvfb-run -a -s '-screen 0 1440x900x24' dbus-run-session -- python -u tests/gpui_ux.py
xvfb-run -a -s '-screen 0 1280x900x24' dbus-run-session -- python -u tests/sound.py
xvfb-run -a -s '-screen 0 1280x900x24' dbus-run-session -- python -u tests/sound.py --pipewire
VK_ICD_FILENAMES=/dev/null xvfb-run -a -s '-screen 0 1152x800x24' dbus-run-session -- python -u tests/sharing.py
VK_ICD_FILENAMES=/dev/null xvfb-run -a -s '-screen 0 1152x800x24' dbus-run-session -- python -u tests/management.py
VK_ICD_FILENAMES=/dev/null xvfb-run -a -s '-screen 0 1152x800x24' dbus-run-session -- python -u tests/tray.py
VK_ICD_FILENAMES=/dev/null xvfb-run -a -s '-screen 0 1152x800x24' dbus-run-session -- python -u tests/languages.py
VK_ICD_FILENAMES=/dev/null xvfb-run -a -s '-screen 0 1152x800x24' dbus-run-session -- python -u tests/native.py --fullscreen
CYCLES=3 MAX_CONNECT_MS=1500 MAX_SERVER_DELTA_MIB=8 VK_ICD_FILENAMES=/dev/null xvfb-run -a -s '-screen 0 1152x800x24' dbus-run-session -- python -u tests/reconnect.py --native --relay
for mode in --direct --relay; do
    xvfb-run -a -s '-screen 0 800x600x24' python -u tests/browser.py "$mode"
    if [ "$mode" = --direct ]; then
        export EXPECT_XSHM=pixmap EXPECT_DIRECT_DECODE=1
    else
        export EXPECT_XSHM=image RAYDESK_X11_SHM=put
        unset EXPECT_DIRECT_DECODE
    fi
    VK_ICD_FILENAMES=/dev/null xvfb-run -a -s '-screen 0 1152x800x24' dbus-run-session -- python -u tests/native.py "$mode"
done
