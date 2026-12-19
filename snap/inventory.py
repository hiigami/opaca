"""Emit the locked Linux amd64 Rust dependency inventory without local paths."""
import json
from pathlib import Path
import subprocess
import tomllib

target = "x86_64-unknown-linux-gnu"
lock = tomllib.loads(Path("Cargo.lock").read_text())
digests = {(p["name"], p["version"], p["source"]): p["checksum"]
           for p in lock["package"] if "source" in p}
graph = json.loads(subprocess.check_output([
    "cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target,
]))
names = {p["id"]: f"{p['name']}@{p['version']}" for p in graph["packages"]}
edges = {n["id"]: sorted(names[i] for i in n["dependencies"])
         for n in graph["resolve"]["nodes"]}
packages = []
for p in graph["packages"]:
    item = {"name": p["name"], "version": p["version"], "license": p["license"],
            "dependencies": edges[p["id"]]}
    if p["id"] not in graph["workspace_members"]:
        item["sha256"] = digests[p["name"], p["version"], p["source"]]
    packages.append(item)
print(json.dumps({"target": target, "packages": packages}, indent=2))
