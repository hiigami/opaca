#!/bin/bash
# Run at the repository root with the exact poppler-data source directory.
set -euo pipefail
data=${1:?Provide the directory containing Ubuntu poppler-data source files}
output=${2:?Provide a new output .tar.gz path}
pango=${3:?Provide the upstream pango-1.58.3.tar.xz archive}
test ! -e "$output"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
root="$work/opaca-source"
mkdir -p "$root"/{.cargo,artwork,tools,poppler-data-source}
cp Cargo.toml Cargo.lock build.rs README.md STATUS.md LICENSE SECURITY.md THIRD_PARTY_NOTICES.md "$root/"
cp artwork/opaca-ink-ribbon-green.png "$root/artwork/"
cp --parents src/*.rs src/*.c src/ui/*.rs tests/*.rs examples/*.rs \
    snap/*.sh snap/*.py snap/README.md snap/snapcraft.yaml \
    snap/gui/icon.png snap/gui/opaca.desktop "$root/"
cp tools/*.py tools/*.sh "$root/tools/"
cp "$pango" "$root/pango-1.58.3.tar.xz"
(
    cd "$root"
    echo 'bab2411e28bfa926997be9846761ca67f6eb333f57d3bd6ef27fc576f9a38aac  pango-1.58.3.tar.xz' | sha256sum -c -
)
cp "$data"/poppler-data_0.4.12-1build1.dsc "$data"/poppler-data_0.4.12-1build1.debian.tar.xz \
   "$data"/poppler-data_0.4.12.orig{,-ai0}.tar.gz \
   "$data"/poppler-data_0.4.12.orig-from-ghostscript.tar.xz "$root/poppler-data-source/"
(
    cd "$root/poppler-data-source"
    echo '9d4b5f9769afc29c8a3aa8ef343da5d66a3ee9a3f049606b7be134884f6afbda  poppler-data_0.4.12-1build1.dsc' | sha256sum -c -
    awk '/^Checksums-Sha256:/{go=1;next}/^Files:/{go=0}go{print $1"  "$3}' *.dsc | sha256sum -c -
)
(
    cd "$root"
    cargo vendor --locked vendor >.cargo/config.toml
    export CARGO_NET_OFFLINE=true
    python3 snap/inventory.py > rust-inventory.json
    python3 snap/notices.py > rust-notices.txt
)
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -C "$work" -czf "$output" opaca-source
sha256sum "$output"
