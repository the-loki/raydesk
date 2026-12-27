#!/bin/sh
set -eu
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-target/portable}
export BIN=$CARGO_TARGET_DIR/release
cargo build --locked --release --workspace --bins --example codec_bench --features raydesk-client/portable-h264
for app in raydesk raydesk-host; do
    libs=$(ldd "$BIN/$app")
    if printf '%s\n' "$libs" | grep -E 'not found|libavcodec|libavutil|libswscale|libcuda|libnvidia-encode|libnvcuvid'; then
        echo "Unexpected external codec dependency in $app" >&2
        exit 1
    fi
    printf '%s linked libraries ' "$app"
    printf '%s\n' "$libs" | wc -l
done
cargo test --locked --release -p raydesk-client --features portable-h264 --test codec
cargo test --locked --release -p raydesk-client --features portable-h264 --test codec without_a_driver -- --ignored
xvfb-run -a -s '-screen 0 800x600x24' python -u tests/browser.py --direct
export XDG_RUNTIME_DIR=$(mktemp -d)
EXPECT_XSHM=pixmap EXPECT_DIRECT_DECODE=1 VK_ICD_FILENAMES=/dev/null xvfb-run -a -s '-screen 0 1152x800x24' dbus-run-session -- python -u tests/native.py --relay
