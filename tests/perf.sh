#!/bin/sh
set -eu
mkdir -p target/qa
cc -std=c11 -D_POSIX_C_SOURCE=200809L -O2 -Wall -Wextra -Werror tests/perf/motion.c -lX11 -o target/qa/motion
export BIN=target/release
if [ "${1:-}" = --source ]; then
    export KEY_LOG=$(mktemp)
    export SLOW_SOURCE=1
    exec xvfb-run -a -s '-screen 0 1920x1080x24' python -u tests/perf/check_source.py
fi
exec xvfb-run -a -s '-screen 0 1920x1080x24' dbus-run-session -- python -u tests/perf.py "$@"
