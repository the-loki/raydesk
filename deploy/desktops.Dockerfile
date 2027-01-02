FROM rust:1-bookworm@sha256:2c873f08f668851095c2df73442a1a3097ba696d5a3ad46b05b52b69cf6b2e19 AS compiler
ENV RAYDESK_NVENC_INCLUDE=/opt/raydesk/nvcodec
COPY deploy/nvenc-header.sh /tmp/
RUN sh /tmp/nvenc-header.sh
FROM python:3.12-slim-trixie@sha256:df5f432ededef71dda688441d1e57f631b2427541ac6cce5cf65da41745d3f76 AS test
ARG TEST_UID=1000
ARG DEBIAN_FRONTEND=noninteractive
ARG MIRROR=deb.debian.org
ARG PIP_INDEX_URL=https://pypi.org/simple
RUN getent passwd "$TEST_UID" >/dev/null || useradd -u "$TEST_UID" -M -d /src/.cache/home raytest
RUN sed -i "s|http://deb.debian.org|https://$MIRROR|g" /etc/apt/sources.list.d/debian.sources && \
    apt-get -o Acquire::Retries=4 update && apt-get -o Acquire::Retries=4 install --no-install-recommends -y \
    pkg-config build-essential clang libclang-dev nasm cmake libavcodec-dev libavutil-dev libva-dev libpipewire-0.3-dev \
    libfontconfig-dev libxkbcommon-x11-dev libxcb-xfixes0-dev libssl-dev libasound2-dev libpulse-dev libudev-dev lld \
    libxkbcommon-dev libwayland-dev libxcb1-dev libxcb-shm0-dev python3-venv python3-gi python3-pil python3-xlib python3-dbus \
    python3-tk python3-gi-cairo gir1.2-gtk-3.0 chromium xvfb xauth x11-utils x11-xserver-utils xdotool xclip wl-clipboard wayland-utils \
    libx11-dev ffmpeg \
    libgl1-mesa-dri mesa-vulkan-drivers dbus-x11 pipewire pipewire-bin wireplumber xdg-desktop-portal \
    xwayland fonts-noto-cjk fonts-dejavu-core python3-numpy gstreamer1.0-pipewire \
    && /usr/bin/python3 -m venv --system-site-packages /opt/qa && /opt/qa/bin/pip install --no-cache-dir playwright==1.56.0
COPY --from=compiler /usr/local/rustup /usr/local/rustup
COPY --from=compiler /usr/local/cargo/bin /usr/local/cargo/bin
ENV RAYDESK_NVENC_INCLUDE=/opt/raydesk/nvcodec
COPY --from=compiler /opt/raydesk/nvcodec /opt/raydesk/nvcodec
ENV PATH="/opt/qa/bin:/usr/local/cargo/bin:${PATH}" RUSTUP_HOME=/usr/local/rustup
WORKDIR /src
FROM test AS kde
RUN apt-get -o Acquire::Retries=5 install --no-install-recommends -y \
    mesa-va-drivers kwin-wayland kwin-common kwin-style-breeze plasma-workspace at-spi2-core python3-pyatspi \
    qml6-module-org-kde-desktop qml6-module-qtquick-shapes qml6-module-qtquick-effects qml6-module-org-kde-pipewire \
    qml6-module-qtquick-window qml6-module-qtqml-workerscript qml6-module-qtquick-dialogs qml6-module-qt-labs-platform \
    xdg-desktop-portal-kde qt6-wayland qml6-module-org-kde-kirigami qml6-module-qtquick-controls \
    qml6-module-qtquick-layouts qml6-module-qtquick-templates && rm -rf /var/lib/apt/lists/*
FROM kde AS seat
ARG TEST_UID=1000
RUN apt-get -o Acquire::Retries=5 update && apt-get -o Acquire::Retries=5 install --no-install-recommends -y \
    qemu-system-x86 qemu-utils e2fsprogs linux-image-amd64 initramfs-tools systemd-sysv udev libpam-systemd dbus-user-session login \
    xserver-xorg-core xserver-xorg-input-libinput xserver-xorg-legacy xinit xinput libinput-tools sway \
    gnome-shell gnome-settings-daemon xdg-desktop-portal-gnome xdg-desktop-portal-gtk && rm -rf /var/lib/apt/lists/*
RUN user=$(getent passwd "$TEST_UID" | cut -d: -f1) && usermod -d /home/tester -s /bin/bash "$user" && passwd -d "$user" && \
    install -d -o "$TEST_UID" /home/tester /src && echo '. /src/tests/seat/session.sh' > /home/tester/.bash_profile && \
    printf '/dev/vda / ext4 defaults 0 1\nsrc /src 9p trans=virtio,version=9p2000.L,msize=1048576,cache=mmap 0 0\n' > /etc/fstab && \
    printf 'allowed_users=anybody\n' > /etc/X11/Xwrapper.config && \
    mkdir /etc/systemd/system/getty@tty1.service.d && \
    printf '[Service]\nType=simple\nExecStart=\nExecStart=-/sbin/agetty --autologin %s --noclear %%I linux\n' "$user" \
        > /etc/systemd/system/getty@tty1.service.d/login.conf && \
    printf '[Unit]\nRequiresMountsFor=/src\nBefore=getty@tty1.service\n[Service]\nType=oneshot\nExecStart=/bin/sh /src/tests/seat/setup.sh\n[Install]\nWantedBy=multi-user.target\n' \
        > /etc/systemd/system/seat.service && systemctl enable seat.service getty@tty1.service && \
    systemctl set-default multi-user.target && printf '9p\n9pnet_virtio\n' >> /etc/initramfs-tools/modules && update-initramfs -u
COPY deploy/70-raydesk-input.rules /usr/lib/udev/rules.d/
FROM test AS gnome
RUN apt-get -o Acquire::Retries=5 install --no-install-recommends -y \
    gnome-shell gnome-settings-daemon xdg-desktop-portal-gnome xdg-desktop-portal-gtk \
    dconf-cli gsettings-desktop-schemas gnome-session-bin && rm -rf /var/lib/apt/lists/*
