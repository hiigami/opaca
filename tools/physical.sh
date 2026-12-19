#!/bin/bash
# Optional local GNOME session check. Only the app's own widgets receive
# synthetic input or are captured. Never change the login display settings.
set -euo pipefail
ulimit -c 0
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
export WAYLAND_DISPLAY="${WAYLAND_DISPLAY:-wayland-0}"
test -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"
test -r /dev/dri/renderD128
cargo build --release --locked --features gui-test
home=$(mktemp -d)
trap 'rm -rf -- "$home"; cargo build --release --locked' EXIT
export GDK_BACKEND=wayland GTK_A11Y=none REDACTION_CAPTURE=physical
export GSETTINGS_BACKEND=memory DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent
unset DISPLAY LIBGL_ALWAYS_SOFTWARE
sha256sum fixtures/* > .local-build/physical.sha256
HOME="$home" XDG_CONFIG_HOME="$home/config" XDG_CACHE_HOME="$home/cache" XDG_DATA_HOME="$home/data" \
    python3 tools/gui.py 2>&1 | tee evidence/gui-physical.log
grep -q '^display=GdkWaylandDisplay' evidence/gui-physical.log
case "${GSK_RENDERER:-cairo}" in
    cairo) grep -q '^renderer=GskCairoRenderer' evidence/gui-physical.log ;;
    gl) grep -q '^renderer=GskGLRenderer gpu_device=true' evidence/gui-physical.log ;;
    vulkan) grep -q '^renderer=GskVulkanRenderer gpu_device=true' evidence/gui-physical.log ;;
    *) exit 2 ;;
esac
sha256sum --check --quiet .local-build/physical.sha256
{
    python3 tools/recipient.py
    cargo run --release --locked --example recipient
} 2>&1 | tee evidence/physical-recipient.log
python3 tools/performance.py evidence/gui-physical.log
