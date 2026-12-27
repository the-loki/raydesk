ARG BASE=raydesk-test
FROM ${BASE}
RUN apt-get -o Acquire::Retries=4 update && \
    DEBIAN_FRONTEND=noninteractive apt-get -o Acquire::Retries=4 install --no-install-recommends -y \
    xserver-xorg-core xserver-xorg-video-dummy x11-xserver-utils && rm -rf /var/lib/apt/lists/*
COPY deploy/virtual-120.conf /etc/X11/
