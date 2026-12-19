"""Observe an empty Opaca snap and its Glycin loader without reading document data."""
from pathlib import Path
import subprocess
import time

PROFILE = "snap.opaca.opaca (enforce)"
PROC = Path("/proc")


def status(pid):
    path = PROC / str(pid)
    info = dict(line.split(":", 1) for line in (path / "status").read_text().splitlines())
    return {
        "name": info["Name"].strip(),
        "parent": int(info["PPid"]),
        "profile": (path / "attr/current").read_text().strip(),
        "mode": int(info.get("Seccomp", -1)),
        "filters": int(info.get("Seccomp_filters", -1)),
        "nnp": int(info.get("NoNewPrivs", -1)),
    }


def children(pid):
    # GLib can launch the loader from a non-main thread.
    for thread in (PROC / str(pid) / "task").iterdir():
        try:
            yield from (thread / "children").read_text().split()
        except FileNotFoundError:
            continue


def protected(editor, loader):
    return (editor["name"] == "opaca" and loader["name"] == "glycin-image-rs"
            and editor["profile"] == loader["profile"] == PROFILE
            and editor["mode"] == loader["mode"] == 2 and loader["nnp"] == 1
            and loader["filters"] > editor["filters"] >= 1)


def observe(app):
    deadline = time.monotonic() + 15
    while app.poll() is None and time.monotonic() < deadline:
        try:
            editor = status(app.pid)
            if editor["name"] == "opaca":
                for pid in children(app.pid):
                    try:
                        child = status(pid)
                    except OSError:
                        continue
                    if child["parent"] == app.pid and child["name"] == "glycin-image-rs":
                        return editor, child
        except OSError:
            # The launcher changes credentials before exec. Short-lived children may exit.
            pass
        time.sleep(.05)
    return None


def main():
    if subprocess.run(["pgrep", "-x", "opaca"], stdout=subprocess.DEVNULL).returncode != 1:
        raise SystemExit("Close all Opaca windows before running this check.")
    snap = Path("/snap/opaca/current").resolve()
    platform = Path("/snap/gnome-core26/current").resolve()
    print("Opaca", snap.name, "GNOME", platform.name, flush=True)
    print("Leave the blank editor open. Do not select a document. Wait for the quit prompt.",
          flush=True)
    app = subprocess.Popen(["snap", "run", "opaca"])
    pair = observe(app)
    if pair:
        for item in pair:
            print(item["name"], item["profile"], "seccomp", item["mode"],
                  "filters", item["filters"], "NoNewPrivs", item["nnp"], flush=True)
    else:
        print("No readable direct image loader observed.", flush=True)
    if app.poll() is None:
        print("Now quit Opaca with Ctrl+Q.", flush=True)
    code = app.wait()
    if code:
        raise SystemExit(f"Opaca exited with status {code}")
    if not pair or not protected(*pair):
        raise SystemExit("INCONCLUSIVE: additional loader protection unconfirmed. Keep the output.")
    print("PASS: enforced snap labels and higher seccomp filter count on the image loader.")
    print("This measures filter counts only. It does not verify filter rules or Bubblewrap.")


if __name__ == "__main__":
    main()
