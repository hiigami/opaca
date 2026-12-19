"""Collect upstream attribution from the locked Linux amd64 Cargo graph."""
import json
from pathlib import Path
import subprocess
import sys

metadata = json.loads(subprocess.check_output([
    "cargo", "metadata", "--locked", "--format-version", "1",
    "--filter-platform", "x86_64-unknown-linux-gnu",
]))
for package in sorted(metadata["packages"], key=lambda p: (p["name"], p["version"])):
    if package["id"] in metadata["workspace_members"]:
        continue
    root = Path(package["manifest_path"]).parent
    files = sorted(path for path in root.iterdir() if path.is_file()
                   and path.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT")))
    if not files or not package["license"]:
        sys.exit(f"Review licensing for {package['name']} {package['version']}")
    print(f"\n{package['name']} {package['version']} ({package['license']})")
    for path in files:
        print(f"\n{path.name}\n{path.read_text(encoding='utf-8')}")
