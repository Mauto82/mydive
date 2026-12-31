#!/bin/sh
# The desktop's session: display, message bus, window manager. The accessibility bus starts by
# itself, at the first question. Without -noreset the server starts over each time its last client
# leaves, and the background goes.
set -eu
rm -f /tmp/.X1-lock /tmp/.X11-unix/X1 "$XDG_RUNTIME_DIR/bus"
Xvfb "$DISPLAY" -screen 0 "${SCREEN:-1280x800x24}" -nolisten tcp -ac -noreset >/tmp/xvfb.log 2>&1 &
dbus-daemon --session --nofork --nopidfile --address="$DBUS_SESSION_BUS_ADDRESS" >/tmp/dbus.log 2>&1 &
for _ in $(seq 1 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
xsetroot -solid '#3a5a78'
exec openbox
