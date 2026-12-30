#!/bin/sh
set -eu
# Packaging later lists the dependencies offline, which also reads the crates of the build host.
cargo fetch --locked
export GPUI_SHADERS_DIR="/src/target/shaders"
mkdir -p "$GPUI_SHADERS_DIR"
cp "$CARGO_HOME"/registry/src/*/gpui_renderer_d3d11-0.3.0/src/shaders.hlsl "$GPUI_SHADERS_DIR/"
export WINEPREFIX=$(mktemp -d) WINEDEBUG=-all WINEDLLOVERRIDES="d3dcompiler_47=n;mscoree,mshtml="
(
    cd "$GPUI_SHADERS_DIR"
    for name in quad opaque_quad shadow path_tile underline monochrome_sprite subpixel_sprite polychrome_sprite; do
        for stage in vertex fragment; do
            if [ "$stage" = vertex ]; then profile=vs; else profile=ps; fi
            file="${name}_$profile.cso"
            /usr/lib/wine/wine64 /opt/fxc/fxc.exe /nologo /T "${profile}_4_1" /E "${name}_$stage" /Fo "$file" /O3 shaders.hlsl
            [ "$(head -c 4 "$file")" = DXBC ]
        done
    done
)
export CXXSTDLIB_x86_64_pc_windows_gnu=""
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-C link-arg=-Wl,-Bstatic,--start-group,-lstdc++,-lwinpthread,-lgcc,-lgcc_eh,-lmingwex,-lmsvcrt,-lkernel32,--end-group"
cargo build --locked --release --target x86_64-pc-windows-gnu -p raydesk-client -p raydesk
for binary in raydesk raydesk-host; do
    path="target/x86_64-pc-windows-gnu/release/$binary.exe"
    test -s "$path"
    if x86_64-w64-mingw32-objdump -p "$path" | grep -Ei 'DLL Name: (lib(stdc\+\+|gcc|winpthread)|nvcuda|nvencodeapi|nvcuvid)'; then
        echo "Unexpected MinGW runtime or NVIDIA driver dependency in $path" >&2
        exit 1
    fi
    # Older GNU ld versions mark thread-local offsets as addresses. Windows then changes them when it moves the program.
    if x86_64-w64-mingw32-objdump -p "$path" | grep -q ' HIGHLOW$'; then
        echo "$path contains 32-bit addresses and would crash on Windows" >&2
        exit 1
    fi
done
