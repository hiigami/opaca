#!/bin/bash
set -eu
export GDK_BACKEND=x11 GSK_RENDERER=cairo GTK_A11Y=none
export XDG_RUNTIME_DIR=$(mktemp -d)
trap 'rm -rf -- "$XDG_RUNTIME_DIR"' EXIT
export XDG_STATE_HOME="$XDG_RUNTIME_DIR/state"
mkdir -p "$XDG_STATE_HOME"
xvfb-run -a -s "-screen 0 1280x900x24 -nolisten tcp" env GSETTINGS_BACKEND=memory dbus-run-session -- "$@"
