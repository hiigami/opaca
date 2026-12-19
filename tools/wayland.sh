#!/bin/bash
# Private GNOME compositor, no connection to the login session.
set -eu
if [[ ${1:-} != --inside ]]; then
  export XDG_RUNTIME_DIR=$(mktemp -d)
  trap 'rm -rf -- "$XDG_RUNTIME_DIR"' EXIT
  export HOME="$XDG_RUNTIME_DIR/home" XDG_CONFIG_HOME="$XDG_RUNTIME_DIR/config" XDG_CACHE_HOME="$XDG_RUNTIME_DIR/cache" XDG_DATA_HOME="$XDG_RUNTIME_DIR/data"
  export XDG_STATE_HOME="$XDG_RUNTIME_DIR/state"
  mkdir -p "$XDG_STATE_HOME" "$HOME" "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" "$XDG_DATA_HOME"
  unset DISPLAY WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS SESSION_MANAGER
  # A fresh GNOME account opens the overview and welcome dialog. Occluded
  # windows can stop receiving Wayland frames. Only this temporary profile
  # is configured, before starting its private D-Bus and compositor.
  export GSETTINGS_BACKEND=keyfile LIBGL_ALWAYS_SOFTWARE=1 XDG_SESSION_TYPE=wayland
  gsettings set org.gnome.shell start-in-overview false
  gsettings set org.gnome.shell welcome-dialog-last-shown-version "$(gnome-shell --version | awk '{print $NF}')"
  dbus-run-session -- "$0" --inside "$@"
  exit
fi
shift
gnome-shell --headless --no-x11 --wayland-display=opaca-test --virtual-monitor=1920x1200 &
shell=$!
trap 'kill "$shell" 2>/dev/null || true; wait "$shell" || true' EXIT
for _ in {1..150}; do
  kill -0 "$shell"
  if [[ -S $XDG_RUNTIME_DIR/opaca-test ]]; then break; fi
  sleep .1
done
export WAYLAND_DISPLAY=opaca-test GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_A11Y=none
"$@"
