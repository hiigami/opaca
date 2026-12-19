#!/bin/sh
set -eu
: "${CRAFT_PART_INSTALL:?}"
# The GNOME extension prepends its SDK interpreter, which cannot import
# Ubuntu's python3-pil. Use the build environment's Python for the icons.
export PATH="/usr/bin:$PATH"
unset PYTHONHOME PYTHONPATH
python3 -c 'from PIL import Image, ImageDraw'
# The parser clears its environment before exec. Use a transitive ELF
# search path relative to the installed binary, including for its children.
cargo rustc --locked --release --bin opaca-redact -- \
    -C 'link-arg=-Wl,--disable-new-dtags,-rpath,$ORIGIN/../lib/opaca-pango:$ORIGIN/../../gnome-platform/usr/lib/x86_64-linux-gnu:$ORIGIN/../../gnome-platform/usr/lib/x86_64-linux-gnu/pulseaudio:$ORIGIN/../../gpu-2604/mesa-2604/usr/lib/x86_64-linux-gnu'
install -Dm755 target/release/opaca-redact "$CRAFT_PART_INSTALL/usr/bin/opaca"
docs="$CRAFT_PART_INSTALL/usr/share/doc/opaca"
install -Dm644 -t "$docs" LICENSE THIRD_PARTY_NOTICES.md
install -Dm644 /usr/share/doc/poppler-data/copyright "$docs/poppler-data-copyright"
python3 snap/notices.py > "$docs/rust-notices.txt"
install -Dm644 /usr/share/common-licenses/GPL-2 "$docs/GPL-2"
python3 snap/inventory.py > "$docs/rust-inventory.json"
