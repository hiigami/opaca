#!/bin/bash
set -euo pipefail
ulimit -c 0
mkdir -p .local-build evidence
case "${1:-both}" in
  x11) tools/display.sh python3 tools/gui.py 2>&1 | tee evidence/gui-x11.log ;;
  wayland)
    if ! tools/wayland.sh bash -ec 'python3 tools/scale.py; python3 tools/gui.py' >.local-build/gnome.log 2>&1; then
        grep -A5 -E 'panicked|AssertionError|Traceback' .local-build/gnome.log || tail -20 .local-build/gnome.log
        exit 1
    fi
    grep -E '^(GNOME Wayland|display=|renderer=|tile=|capture=|pixel_view=|mask_pixels=|closed=|cycles=|live_change=|fixture=|phase=|open_ms=|stress=|verified_bytes=|published=|slow_heartbeat|edit_cancel|after_paint|[a-z]+ RSS)' .local-build/gnome.log | tee evidence/gui-wayland.log ;;
  both)
    "$0" x11
    sha256sum out/invoice.pdf out/photo.png > .local-build/x11.sha256
    "$0" wayland
    sha256sum --check .local-build/x11.sha256 ;;
  *) exit 2 ;;
esac
