# A throwaway Linux desktop for myDive's tests: a virtual X display, a light window manager, the
# accessibility bus, an editor, a file manager and two browsers. Started by
# spike/scripts/linux-desktop.sh.
#
# Two images: `build` compiles myDive (with the source mounted), `desktop` runs it.
FROM rust:1-slim-trixie AS build
# libdbus: the keychain (Secret Service) in mydive-store.
RUN apt-get update && apt-get install -y --no-install-recommends libdbus-1-dev pkg-config \
    && rm -rf /var/lib/apt/lists/* \
    && rustup component add clippy
ENV CARGO_TARGET_DIR=/target
WORKDIR /src

FROM debian:trixie-slim AS desktop
ENV LANG=en_US.UTF-8
RUN apt-get update && apt-get install -y --no-install-recommends locales \
    && sed -i 's/^# \(en_US.UTF-8\|it_IT.UTF-8\)/\1/' /etc/locale.gen && locale-gen \
    && apt-get install -y --no-install-recommends \
        xvfb openbox dbus at-spi2-core x11-utils x11-xserver-utils xdotool xclip x11vnc \
        x11-xkb-utils xkb-data procps curl python3 libdbus-1-3 ca-certificates \
        fonts-dejavu-core fonts-noto-color-emoji adwaita-icon-theme shared-mime-info \
        mousepad thunar xterm zenity chromium firefox-esr \
    && rm -rf /var/lib/apt/lists/*
# The toolkits the programs above do not use: GTK 4 and Qt 6.
RUN apt-get update && apt-get install -y --no-install-recommends gnome-text-editor featherpad \
    && rm -rf /var/lib/apt/lists/*
# In a container Chromium cannot make its own sandbox. A virtual machine needs none of this.
RUN echo 'export CHROMIUM_FLAGS="$CHROMIUM_FLAGS --no-sandbox --no-first-run"' \
        > /etc/chromium.d/container \
    && useradd -m -u 1000 -s /bin/bash agent \
    && install -d -o agent -g agent -m 700 /run/user/1000 \
    && install -d -m 1777 /tmp/.X11-unix
# Firefox's welcome pages take the keys a moment after it opens.
RUN install -d /etc/firefox/policies && echo '{"policies": {"OverrideFirstRunPage": "", \
        "OverridePostUpdatePage": "", "SkipTermsOfUse": true, "DontCheckDefaultBrowser": true, \
        "DisableTelemetry": true, "UserMessaging": {"SkipOnboarding": true}}}' \
        > /etc/firefox/policies/policies.json
COPY session.sh /usr/local/bin/session
USER agent
WORKDIR /home/agent
# Here and not in the session, so that every `docker exec` is in it.
ENV DISPLAY=:1 XDG_RUNTIME_DIR=/run/user/1000 XDG_SESSION_TYPE=x11 \
    DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus
CMD ["session"]
