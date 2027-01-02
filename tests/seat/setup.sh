# Runs as root before the user of the virtual machine logs in.
cp /src/deploy/70-raydesk-input.rules /usr/lib/udev/rules.d/
udevadm control --reload
modprobe uinput
udevadm trigger --name-match=uinput
# Two programs reach each other only through a network that is not the loopback.
printf '[NetDev]\nName=net0\nKind=dummy\n' >/etc/systemd/network/net0.netdev
printf '[Match]\nName=net0\n[Network]\nAddress=10.77.0.2/24\nGateway=10.77.0.1\n' >/etc/systemd/network/net0.network
systemctl start systemd-networkd
# The tests compare distances, which the desktop would speed up.
mkdir -p /etc/X11/xorg.conf.d
printf 'Section "InputClass"\nIdentifier "flat"\nMatchIsPointer "on"\nMatchDriver "libinput"\nOption "AccelProfile" "flat"\nEndSection\n' \
    >/etc/X11/xorg.conf.d/90-flat.conf
systemd-run -q sh -c 'libinput debug-events >/src/target/seat/out/events 2>&1'
# A test may ask for another terminal, as somebody does who switches to another user.
cat >/run/terminal.py <<'PYTHON'
import fcntl
import os
import time
console = os.open("/dev/tty0", os.O_RDWR)
while True:
    time.sleep(.1)
    try:
        number = int(open("/tmp/terminal").read())
    except (OSError, ValueError):
        continue
    os.unlink("/tmp/terminal")
    fcntl.ioctl(console, 0x5606, number)  # VT_ACTIVATE
PYTHON
systemd-run -q python3 /run/terminal.py
