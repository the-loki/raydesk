ARG BASE=rust:1-bookworm@sha256:2c873f08f668851095c2df73442a1a3097ba696d5a3ad46b05b52b69cf6b2e19
FROM ${BASE} AS build
ARG DEBIAN_FRONTEND=noninteractive
ARG MIRROR=deb.debian.org
RUN sed -i "s|http://deb.debian.org|https://$MIRROR|g" /etc/apt/sources.list.d/debian.sources && \
    apt-get -o Acquire::Retries=4 update && apt-get -o Acquire::Retries=4 install --no-install-recommends -y \
    pkg-config clang libclang-dev lld cmake nasm libfontconfig-dev libwayland-dev \
    libxkbcommon-dev libxcb1-dev libxkbcommon-x11-dev libvulkan1 libpipewire-0.3-dev \
    libavcodec-dev libavutil-dev libva-dev libxfixes-dev libxtst-dev libx11-dev \
    libssl-dev libasound2-dev libpulse-dev libudev-dev libxcb-xfixes0-dev libxcb-shm0-dev \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
ENV CARGO_NET_RETRY=6 CARGO_HTTP_TIMEOUT=90
RUN rustup component add rustfmt clippy
ENV RAYDESK_NVENC_INCLUDE=/opt/raydesk/nvcodec
COPY deploy/nvenc-header.sh /tmp/
RUN sh /tmp/nvenc-header.sh
FROM build AS test
ARG TEST_UID=1000
RUN getent passwd "$TEST_UID" >/dev/null || useradd -u "$TEST_UID" -M -d /src/.cache/home raytest
RUN apt-get -o Acquire::Retries=4 update && apt-get -o Acquire::Retries=4 install --no-install-recommends -y \
    chromium python3-venv python3-pil python3-numpy python3-xlib python3-tk \
    dbus-x11 openbox xcompmgr xdg-desktop-portal-gtk python3-gi python3-gi-cairo gir1.2-gtk-3.0 xvfb x11-utils x11-apps xauth xdotool xclip wl-clipboard \
    fonts-noto-cjk fonts-dejavu-core sway swaybg grim foot wayland-utils \
    pipewire pipewire-pulse wireplumber pulseaudio pulseaudio-utils xdg-desktop-portal xdg-desktop-portal-wlr \
    libgl1-mesa-dri mesa-vulkan-drivers mesa-va-drivers intel-media-va-driver vainfo ffmpeg iproute2 procps \
    && rm -rf /var/lib/apt/lists/* && echo 'autospawn = no' > /etc/pulse/client.conf.d/raydesk.conf
ARG PIP_INDEX_URL=https://pypi.org/simple
RUN python3 -m venv --system-site-packages /opt/qa && \
    /opt/qa/bin/pip install --no-cache-dir playwright==1.56.0
ENV PATH="/opt/qa/bin:${PATH}"
