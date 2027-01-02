ARG BASE=python:3.10-slim-bookworm
FROM ${BASE}
ARG MIRROR=deb.debian.org
ARG PIP_INDEX_URL=https://pypi.org/simple
ARG TEST_UID=1000
ENV DEBIAN_FRONTEND=noninteractive
RUN sed -i "s|http://deb.debian.org|https://$MIRROR|g" /etc/apt/sources.list.d/debian.sources && \
    apt-get -o Acquire::Retries=4 update && apt-get -o Acquire::Retries=4 install -y --no-install-recommends \
    dbus-x11 systemd desktop-file-utils xvfb xauth xclip xdotool libgl1-mesa-dri fonts-noto-cjk \
    python3-tk python3-xlib python3-pil python3-venv && \
    /usr/bin/python3 -m venv --system-site-packages /opt/qa && \
    /opt/qa/bin/pip install --no-cache-dir playwright==1.56.0 && \
    (getent passwd "$TEST_UID" >/dev/null || useradd -u "$TEST_UID" -M -d /tmp raytest)
ARG DEB=12
ARG PACKAGE
COPY ${PACKAGE} /pkgs/
RUN if [ -f /pkgs/*.tar.gz ]; then \
        pw=libpipewire-0.3-0 && if [ "$DEB" = 13 ]; then pw=${pw}t64; fi && \
        apt-get -o Acquire::Retries=4 install -y --no-install-recommends \
          "$pw" libpulse0 libxkbcommon-x11-0 libfontconfig1 libwayland-client0 libegl1 libgl1 libvulkan1 && \
        ! ldconfig -p | grep -E 'libavcodec|libswscale|libavutil' && \
        mkdir /opt/raydesk && tar xf /pkgs/*.tar.gz -C /opt/raydesk --strip-components=1; \
    else \
        apt-get -o Acquire::Retries=4 install -y --no-install-recommends /pkgs/*.deb && \
        desktop-file-validate /usr/share/applications/raydesk.desktop; \
    fi && rm -rf /var/lib/apt/lists/* /pkgs
USER ${TEST_UID}
WORKDIR /src
ENV PATH="/opt/qa/bin:${PATH}" HOME=/tmp EXPECT_XSHM=1 VK_ICD_FILENAMES=/dev/null
CMD ["sh","-ec","export XDG_RUNTIME_DIR=$(mktemp -d); if [ -d /opt/raydesk/bin ]; then export BIN=/opt/raydesk/bin; else export BIN=/usr/bin; dbus-run-session -- systemd-analyze --user verify /usr/lib/systemd/user/raydesk.service; fi; xvfb-run -a -s '-screen 0 1152x800x24' dbus-run-session -- python -u tests/native.py"]
