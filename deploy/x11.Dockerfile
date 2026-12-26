ARG QA_IMAGE=raydesk-test
FROM ${QA_IMAGE}
ARG DEBIAN_FRONTEND=noninteractive
RUN apt-get -o Acquire::Retries=4 update && apt-get -o Acquire::Retries=4 install -y --no-install-recommends \
    wmctrl x11-xserver-utils dconf-cli dbus-user-session \
    xfce4-session xfwm4 xfce4-panel xfdesktop4 xfce4-settings mousepad \
    mate-session-manager marco mate-panel mate-settings-daemon caja pluma \
    && rm -rf /var/lib/apt/lists/*
