ARG BASE
FROM ${BASE}
ARG TEST_UID=1000
ARG PACKAGE
RUN pacman -Syu --noconfirm
COPY ${PACKAGE} /pkgs/
# Look for missing libraries before the desktop tools bring in their own.
RUN pacman -U --noconfirm /pkgs/*.pkg.tar.zst && \
    for app in raydesk raydesk-host raydesk-server; do \
        libs=$(ldd "/usr/bin/$app") && ! printf '%s\n' "$libs" | grep 'not found' || exit 1; \
    done && \
    pacman -S --noconfirm --needed dbus desktop-file-utils xorg-server-xvfb xorg-xauth xclip xdotool mesa \
        noto-fonts-cjk python python-xlib python-pillow tk && \
    desktop-file-validate /usr/share/applications/raydesk.desktop && \
    rm -rf /var/cache/pacman/pkg/* /pkgs && \
    (getent passwd "$TEST_UID" >/dev/null || useradd -u "$TEST_UID" -M -d /tmp raytest)
USER ${TEST_UID}
WORKDIR /src
ENV HOME=/tmp EXPECT_XSHM=1 VK_ICD_FILENAMES=/dev/null BIN=/usr/bin
CMD ["sh","-ec","export XDG_RUNTIME_DIR=$(mktemp -d); dbus-run-session -- systemd-analyze --user verify /usr/lib/systemd/user/raydesk-host.service; xvfb-run -a -s '-screen 0 1152x800x24' dbus-run-session -- python -u tests/native.py"]
