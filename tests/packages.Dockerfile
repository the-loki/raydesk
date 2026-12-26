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
COPY *~deb${DEB}_amd64.deb /pkgs/
RUN apt-get -o Acquire::Retries=4 install -y --no-install-recommends /pkgs/*.deb && \
    desktop-file-validate /usr/share/applications/raydesk.desktop && \
    rm -rf /var/lib/apt/lists/* /pkgs
USER ${TEST_UID}
WORKDIR /src
ENV PATH="/opt/qa/bin:${PATH}" HOME=/tmp BIN=/usr/bin EXPECT_XSHM=1 VK_ICD_FILENAMES=/dev/null
CMD ["sh","-ec","export XDG_RUNTIME_DIR=$(mktemp -d); dbus-run-session -- systemd-analyze --user verify /usr/lib/systemd/user/raydesk-host.service; xvfb-run -a -s '-screen 0 1152x800x24' dbus-run-session -- python -u tests/native.py"]
