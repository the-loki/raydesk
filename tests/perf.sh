#!/bin/sh
set -eu
mkdir -p target/qa
cc -std=c11 -D_POSIX_C_SOURCE=200809L -O2 -Wall -Wextra -Werror tests/perf/motion.c -lX11 -o target/qa/motion
export BIN=${BIN:-target/release}
export VIDEO_SIZE=${VIDEO_SIZE:-1920x1080}
case "$VIDEO_SIZE" in
    1920x1080|2560x1440|3840x2160) ;;
    *) echo "Expected VIDEO_SIZE=1920x1080, 2560x1440 or 3840x2160" >&2; exit 2 ;;
esac
if [ "${1:-}" = --source ]; then
    export KEY_LOG=$(mktemp)
    export SLOW_SOURCE=1
    exec xvfb-run -a -s "-screen 0 ${VIDEO_SIZE}x24" python -u tests/perf/check_source.py
fi
case " $* " in
    *" --kde "*|*" --gnome "*)
        desktop=gnome
        case " $* " in *" --kde "*) desktop=kde ;; esac
        export SOURCE_HZ=${SOURCE_HZ:-60}
        exec xvfb-run -a -s "-screen 0 ${VIDEO_SIZE}x24" dbus-run-session -- tests/portals.sh "$desktop" --perf "$@" ;;
    *" --sway "*)
        export SOURCE_HZ=${SOURCE_HZ:-60}
        exec xvfb-run -a -s "-screen 0 ${VIDEO_SIZE}x24" dbus-run-session -- tests/wayland.sh --perf "$@" ;;
esac
exec xvfb-run -a -s "-screen 0 ${VIDEO_SIZE}x24" dbus-run-session -- python -u tests/perf.py "$@"
