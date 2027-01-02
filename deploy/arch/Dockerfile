FROM archlinux:base-devel@sha256:b24d40a3edadc14246e3a45f250e92e4f3b64a2ba56d0ba9af91e22e3f5f9dd8
ARG TEST_UID=1000
RUN pacman -Syu --noconfirm --needed rust clang cmake nasm pkgconf python namcap \
    ffmpeg libva libpipewire libpulse libxcb libxkbcommon libxkbcommon-x11 fontconfig wayland libglvnd vulkan-icd-loader ca-certificates && \
    rm -rf /var/cache/pacman/pkg/*
# makepkg refuses to run as root and needs a passwd entry for its caller.
RUN getent passwd "$TEST_UID" >/dev/null || useradd -u "$TEST_UID" -M -d /src/.cache/home builder
ENV CARGO_NET_RETRY=6 CARGO_HTTP_TIMEOUT=90 RAYDESK_NVENC_INCLUDE=/opt/raydesk/nvcodec
COPY deploy/nvenc-header.sh /tmp/
RUN sh /tmp/nvenc-header.sh
WORKDIR /src
