"""Run x6 against disposable copies of the earlier synthetic snap projects."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time
import unicodedata

ROOT = Path(__file__).resolve().parents[1]
CURRENT = Path("/snap/opaca/current")
X6 = "ec1e8b809dc9b90d3762840579ef9116d539d6138ebe53d4f89191afa76a5363"
# Original, project, project digest, approved output digest.
CASES = [
    ("invoice.pdf", "private.opaca",
     "8825b2b5d3dd611addaa9f74fd1066d7f6ad0a4d808924e377aa810f91b8ed8a",
     "8d9166dd3fd2cce3a1ffd2e8c7fc9710663171a7e75b36215acc5490fa841c45"),
    ("phone.jpg", "phone.opaca",
     "1d4fb5986105a64fe4353bde3ac6208eb046e6e59e6587adcb1cdfcb2d8d8f0a",
     "d55e03d9790cd585b4dbf66a12d5999eec6e3db23cc2e4bab1205bd49e9a9845"),
    ("pair0.png", "pair0.opaca",
     "74d6ea09238d78c89fbd42c903ab0d8483e0027af157a1ea3baad2ce18b98e10",
     "74393045c2368f0692ecdcbeb43fbf3de4920678de208ac3def01f40abeff546"),
]


def check(condition, message):
    if not condition:
        raise SystemExit(message)


def digest(path):
    check(path.is_file() and not path.is_symlink(), f"Missing or unsafe file {path}")
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def revision():
    check(CURRENT.resolve().name == "x6" and digest(CURRENT / "usr/bin/opaca") == X6,
          "Expected the verified x6 binary. Stop and review the installed revision.")


def verify(folder, case, previous):
    name, project, _, expected = case
    source = folder / name
    saved = folder / project
    check(digest(source) == digest(ROOT / "fixtures" / name), "Original changed")
    digest(saved)
    check(saved.stat().st_mode & 0o077 == 0, "Private project permissions changed")
    data = json.loads(saved.read_bytes())
    check("Pango 1.58.3" in data["renderer"] and data["doc"] == previous["doc"],
          "The project was not saved by x6 with the original document")
    check(data["states"][:2] == previous["states"], "Original history changed")
    if name == "invoice.pdf":
        check(len(data["states"]) == 3 and data["cursor"] == 2,
              "Expected one new replacement after Redo")
        edits = data["states"][2]
        check(len(edits) == 2 and edits[0] == previous["states"][1][0]
              and edits[1]["page"] == 0 and edits[1]["style"]
              and unicodedata.normalize("NFC", edits[1]["style"]["text"])
              == "María Núñez", "Accented replacement was not saved correctly")
    else:
        check(data["cursor"] == 1 and data["states"] == previous["states"], "Check saved Redo")
    ext = ".pdf" if name == "invoice.pdf" else ".png"
    outputs = list(folder.glob("*" + ext))
    outputs = [p for p in outputs if p != source]
    check(len(outputs) == 1, f"Expected one exported {ext} in {folder}")
    actual = digest(outputs[0])
    check(actual == expected, f"Export differs from reference. Keep {outputs[0]} for review. SHA256 {actual}")


def x11_window(pid, report=False):
    # Never print desktop window titles or accept a portal window as the editor.
    def prop(*args):
        try:
            result = subprocess.run(["xprop", *args], capture_output=True, text=True,
                                    timeout=3, env={**os.environ, "LC_ALL": "C"})
        except subprocess.TimeoutExpired:
            return ""
        return result.stdout if result.returncode == 0 else ""

    windows = prop("-root", "-f", "_NET_CLIENT_LIST", "32x", "_NET_CLIENT_LIST")
    ids = re.findall(r"0x[0-9a-fA-F]+", windows)
    opaca_pids = []
    for window in reversed(ids):
        info = prop("-id", window, "_NET_WM_PID", "_GTK_APPLICATION_ID")
        found = re.search(r"^_NET_WM_PID.*?=\s*(\d+)", info, re.M)
        if not found:
            continue
        owner = int(found[1])
        if owner == pid:
            return True
        if '"io.snapcraft.opaca"' in info:
            opaca_pids.append(owner)
    if report:
        print(f"Launcher PID {pid}, X11 client count {len(ids)}, Opaca window PIDs {opaca_pids}",
              flush=True)
    return False


def wait_for_x11(app):
    deadline = time.monotonic() + 25
    while app.poll() is None and time.monotonic() < deadline:
        if x11_window(app.pid):
            print("Observed X11 window for editor PID", app.pid, flush=True)
            return True
        time.sleep(.5)
    if app.poll() is None:
        if x11_window(app.pid, report=True):
            return True
        print("STOP. X11 unconfirmed. Cancel the chooser, quit Opaca and send the output.",
              flush=True)
    return False


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--x11", action="store_true",
                        help="Use the X11 backend and confirm the editor PID owns an X window")
    parser.add_argument("invoice", type=Path, help="Earlier Opaca-test folder")
    parser.add_argument("images", type=Path, help="Earlier Opaca-images folder")
    args = parser.parse_args()
    environment = os.environ.copy()
    if args.x11:
        check(os.getenv("DISPLAY") and shutil.which("xprop"), "Need an X display and xprop")
        environment.update(GDK_BACKEND="x11", DISABLE_WAYLAND="1")
        # Keep this local to the launched test. GTK must not select a Wayland socket.
        environment["WAYLAND_DISPLAY"] = "opaca-x11-test-no-wayland"
        subprocess.run(["xprop", "-root", "_NET_CLIENT_LIST"], check=True,
                       stdout=subprocess.DEVNULL, timeout=5)
    revision()
    check(subprocess.check_output(["snap", "debug", "confinement"], text=True).strip() == "strict",
          "Host confinement is not strict")
    row = subprocess.check_output(["snap", "list", "opaca"], text=True,
                                  env={**os.environ, "LC_ALL": "C"}).splitlines()[-1].split()
    check(len(row) >= 6 and row[0] == "opaca" and row[2] == "x6"
          and not {"devmode", "classic", "disabled"}.intersection(row[-1].split(",")),
          "Check x6 confinement and installation")
    print("Desktop", os.getenv("XDG_SESSION_TYPE", "unknown"), "GTK_IM_MODULE",
          os.getenv("GTK_IM_MODULE", "desktop default"), flush=True)
    check(subprocess.run(["pgrep", "-x", "opaca"], stdout=subprocess.DEVNULL).returncode == 1,
          "Close all Opaca windows first")
    # Verify every input before launching an editor. Never write to the prior runs.
    for name, project, expected, _ in CASES:
        base = args.invoice if name == "invoice.pdf" else args.images
        check(digest(base / project) == expected, f"Unexpected test project {project}")
        check(digest(base / name) == digest(ROOT / "fixtures" / name), f"Unexpected fixture {name}")
    root = Path(tempfile.mkdtemp(prefix="Opaca-x6-", dir=Path.home()))
    print("Keep the results in", root, flush=True)
    missing_profiles = []
    for case in CASES:
        name, project, expected, _ = case
        pdf = name == "invoice.pdf"
        base = args.invoice if pdf else args.images
        folder = root / Path(name).stem
        folder.mkdir(mode=0o700)
        for file in (name, project):
            (folder / file).write_bytes((base / file).read_bytes())
            (folder / file).chmod(0o600)
        previous = json.loads((folder / project).read_bytes())
        check(digest(folder / project) == expected and digest(folder / name)
              == bytes(previous["doc"]["hash"]).hex(), "Fixture changed during copy")
        if args.x11:
            print("Leave Locate Original open. Wait for X11 confirmation before selecting a file.",
                  flush=True)
        with subprocess.Popen(["snap", "run", "opaca", str(folder / project)],
                              env=environment) as app:
            profile = ""
            for _ in range(100):
                if app.poll() is not None:
                    break
                try:
                    profile = Path(f"/proc/{app.pid}/attr/current").read_text().strip()
                except OSError:
                    profile = ""
                if profile == "snap.opaca.opaca (enforce)":
                    break
                time.sleep(.1)
            if args.x11:
                observed = wait_for_x11(app)
                if not observed:
                    app.wait()
                    raise SystemExit(f"No X11 editor window confirmed for {name}. No export needed.")
            output = folder / ("redacted-copy.pdf" if pdf else "redacted-copy.png")
            print(f"\nIn Locate Original, browse to this folder and select the source file.\n{folder / name}")
            print("Check the blackout. Press Ctrl+Z, check it disappears, then Ctrl+Shift+Z to restore it.")
            print("Press Ctrl+S and wait for Saved. Press Ctrl+Shift+E.")
            print("Browse to the same folder. Set Name to the filename shown at the end of this path.")
            print(output)
            print("Review all pages. Approve only with the blackout restored. Click Close on Copy exported.")
            if pdf:
                print("Only page 1 is marked. Repetitions on pages 2 and 3 must remain visible.")
                print("AFTER exporting, on page 1 press Ctrl+R. Type María Núñez in the text box.")
                print("Keep the default coordinates. Apply, check the accents, Ctrl+S and wait for Saved.")
            print("Quit with Ctrl+Q to verify this case.", flush=True)
            result = app.wait()
        check(result == 0, f"Opaca exited with status {result} during {name}")
        revision()
        verify(folder, case, previous)
        check(digest(base / project) == expected and digest(base / name) == digest(folder / name),
              "Earlier test files changed")
        print("PASS", name, "saved history, renderer, source and export", flush=True)
        if profile != "snap.opaca.opaca (enforce)":
            missing_profiles.append(name)
    check(not missing_profiles, f"Could not confirm live AppArmor enforcement for {missing_profiles}")
    print("PASS x6 installed editor, enforced AppArmor, accented text and all three reference exports")


if __name__ == "__main__":
    main()
