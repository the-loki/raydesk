#!/bin/sh
# Emulated devices need a desktop on a screen of its own. This runs the tests in a virtual machine
# that has one, and never touches the desktop of this computer.
# usage: tests/seat.sh image
#        BIN=target/trixie/debug tests/seat.sh x11 | sway | kde | gnome [COMMAND]
set -eu
cd "$(dirname "$0")/.."
image=${RAYDESK_IMAGE:-raydesk-seat}
seat=target/seat
if [ "$1" = image ]; then
    shift
    docker build ${RAYDESK_CPUSET:+--cpuset-cpus="$RAYDESK_CPUSET"} --build-arg TEST_UID="$(id -u)" \
        -f deploy/desktops.Dockerfile --target seat -t "$image" "$@" .
    mkdir -p "$seat"
    container=$(docker create "$image" true)
    trap 'docker rm "$container" >/dev/null' EXIT
    docker export "$container" | docker run --rm -i -v "$PWD/$seat:/seat" "$image" sh -ec '
        mkdir /system && tar -x -C /system && rm -f /system/.dockerenv
        echo seat > /system/etc/hostname && echo "127.0.0.1 localhost seat" > /system/etc/hosts
        cp /system/boot/vmlinuz-* /seat/kernel && cp /system/boot/initrd.img-* /seat/initrd
        mke2fs -q -t ext4 -d /system /tmp/disk 16G && qemu-img convert -O qcow2 /tmp/disk /seat/disk
        chmod 644 /seat/kernel /seat/initrd /seat/disk'
    exit
fi
desktop=$1
shift
size=1024x768
case "$desktop" in
    x11) size=800x600 default="python -u tests/browser.py --direct && python -u tests/seat/x11.py && python -u tests/seat/gamepads.py" ;;
    sway) size=800x600 default="python -u tests/wayland.py && python tests/seat/devices.py && python -u tests/seat/gamepads.py" ;;
    kde | gnome) default="python -u tests/portals.py && python tests/seat/devices.py" ;;
    *) exit 2 ;;
esac
rm -rf "$seat/out"
mkdir -p "$seat/out"
printf 'export BIN=%s\n%s\n' "${BIN:-target/debug}" "${*:-$default}" >"$seat/out/command"
docker run --rm -i --init --device /dev/kvm ${RAYDESK_CPUSET:+--cpuset-cpus="$RAYDESK_CPUSET"} --user "$(id -u):$(id -g)" \
    -v "$PWD:/src" -w "/src/$seat" "$image" timeout "${LIMIT:-240}" sh -ec '
    qemu-system-x86_64 -enable-kvm -cpu host -smp 6 -m 6G -nic none -display none -monitor none -serial file:out/serial.log \
        -device "virtio-vga,max_outputs=2,xres=${1%x*},yres=${1#*x}" -device virtio-rng-pci \
        -drive file=disk,if=virtio,format=qcow2 -snapshot -kernel kernel -initrd initrd \
        -virtfs local,path=/src,mount_tag=src,security_model=none,multidevs=remap \
        -append "root=/dev/vda rw quiet console=ttyS0 seat.desktop=$0 $2" &
    machine=$!
    while kill -0 "$machine" 2>/dev/null && ! [ -e out/result ]; do sleep .3; done
    kill "$machine" 2>/dev/null || true
    wait' "$desktop" "$size" "${SEAT_KERNEL:-}" </dev/null || true
cat "$seat/out/log" || cat "$seat/out/session.log" "$seat/out/serial.log"
grep -qx 0 "$seat/out/result"
