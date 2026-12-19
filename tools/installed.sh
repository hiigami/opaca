#!/bin/bash
set -euo pipefail
export PREFIX=$(mktemp -d)
trap 'rm -rf -- "$PREFIX"' EXIT
tools/install.sh
desktop-file-validate "$PREFIX/share/applications/io.snapcraft.opaca.desktop"
desktop="$PREFIX/share/applications/io.snapcraft.opaca.desktop"
test "$(grep -c '^Name=Opaca$' "$desktop")" = 1
"$PREFIX/bin/opaca-redact" --probe
for n in 32 48 64 128 256 512; do
    test -s "$PREFIX/share/icons/hicolor/${n}x${n}/apps/io.snapcraft.opaca.png"
done
export HOME="$PREFIX" XDG_DATA_HOME="$PREFIX/share" XDG_CONFIG_HOME="$PREFIX/config" XDG_CACHE_HOME="$PREFIX/cache"
tools/display.sh python3 tools/desktop.py
keyboard_home="$PREFIX/keyboard"
mkdir "$keyboard_home"
HOME="$keyboard_home" XDG_CONFIG_HOME="$keyboard_home/config" XDG_CACHE_HOME="$keyboard_home/cache" \
    REDACTION_DESKTOP_INPUT=keyboard tools/display.sh python3 tools/desktop.py
tools/install.sh uninstall
test ! -e "$PREFIX/bin/opaca-redact"
test ! -e "$PREFIX/share/opaca-redact/installed.json"
for n in 32 48 64 128 256 512; do
    test ! -e "$PREFIX/share/icons/hicolor/${n}x${n}/apps/io.snapcraft.opaca.png"
done
test ! -e "$PREFIX/share/applications/io.snapcraft.opaca.desktop"
echo "Uninstallation verified"
