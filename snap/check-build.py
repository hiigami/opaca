"""Inspect a local Opaca snap without installing or executing its contents."""
import argparse
import hashlib
from pathlib import Path
import subprocess
import tempfile

import yaml


def require(ok, detail):
    if not ok:
        raise SystemExit(detail)


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("archive", type=Path)
parser.add_argument("--source-root", type=Path, default=Path(__file__).resolve().parents[1],
                    help="Extracted opaca-source tree used to build this archive")
args = parser.parse_args()
root = args.source_root.resolve()
require((root / "rust-inventory.json").is_file(),
        "Pass --source-root pointing to the extracted build source with generated notices")


def read(name):
    data = subprocess.check_output(["unsquashfs", "-cat", args.archive.resolve(), name])
    require(data, f"Empty or missing {name}")
    return data


meta = yaml.safe_load(read("meta/snap.yaml"))
require((meta["name"], meta["version"], meta["confinement"], meta["grade"])
        == ("opaca", "0.1.0", "strict", "devel"), "Unexpected development snap metadata")
require((meta.get("base"), meta.get("architectures"), meta.get("license"))
        == ("core26", ["amd64"], "GPL-3.0-only"), "Review base, architecture or license")
require(set(meta["apps"]) == {"opaca"}, "Review additional snap commands")
app = meta["apps"]["opaca"]
require(app["command"] == "usr/bin/opaca", "Unexpected launcher")
require(app.get("slots") == ["opaca-dbus"] and meta.get("slots") == {
    "opaca-dbus": {"interface": "dbus", "bus": "session", "name": "io.snapcraft.opaca"}
}, "Review session bus ownership")
require(meta.get("hooks") == {"configure": {
    "command-chain": ["snap/command-chain/hooks-configure-fonts"], "plugs": ["desktop"]
}}, "Review hooks and their permissions")
require(set(app["plugs"]) == {"home", "desktop", "desktop-legacy", "opengl", "x11", "wayland"},
        "Review changed application permissions")
providers = {
    "gpu-2604": ("mesa-2604", "gpu-2604"),
    "gnome-core26": ("gnome-core26", "gnome-platform"),
    "gtk-3-themes": ("gtk-common-themes", "data-dir/themes"),
    "icon-themes": ("gtk-common-themes", "data-dir/icons"),
    "sound-themes": ("gtk-common-themes", "data-dir/sounds"),
}
expected = {name: {"interface": "content", "default-provider": provider,
                   "target": f"$SNAP/{target}"} for name, (provider, target) in providers.items()}
expected["desktop"] = {"mount-host-font-cache": False}
require(meta.get("plugs") == expected, "Review snap interfaces, providers and mount targets")
for name in ("icon.png", "opaca.desktop"):
    require(read("meta/gui/" + name) == (root / "snap/gui" / name).read_bytes(),
            f"Launcher asset mismatch for {name}")
docs = "usr/share/doc/opaca/"
for name in ("LICENSE", "THIRD_PARTY_NOTICES.md", "rust-inventory.json", "rust-notices.txt"):
    require(read(docs + name) == (root / name).read_bytes(), f"Source mismatch for {name}")
for name in ("poppler-data-copyright", "GPL-2", "pango-COPYING", "LGPL-2.1"):
    read(docs + name)
for lib in ("pango", "pangocairo", "pangoft2", "pangoxft"):
    name = f"usr/lib/opaca-pango/lib{lib}-1.0.so.0"
    data = read(name)
    require(data.startswith(b"\x7fELF"), f"Invalid library {name}")
    if lib == "pango":
        require(b"1.58.3\0" in data, "Unexpected Pango version")
with tempfile.NamedTemporaryFile() as binary:
    binary.write(read(app["command"]))
    binary.flush()
    dynamic = subprocess.check_output(["readelf", "-dW", binary.name], text=True)
    require(any("(RPATH)" in line and "[$ORIGIN/../lib/opaca-pango:" in line
                for line in dynamic.splitlines()), "Missing private Pango search path")
with args.archive.open("rb") as stream:
    print(hashlib.file_digest(stream, "sha256").hexdigest(), args.archive)
print("Static snap checks passed. Installed confinement and rendering checks remain.")
