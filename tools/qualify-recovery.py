"""Check x6 recovery and two export collisions in a disposable desktop folder."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
EVIDENCE = ROOT / ".local-build/m8/editor"
X6 = "ec1e8b809dc9b90d3762840579ef9116d539d6138ebe53d4f89191afa76a5363"
PROJECT = "a68cd39f3a2d11465f3ef64d4bd46800c2e49b710a68ea6b1508467f46d199bf"
IMAGE = "4cc6dfd218a69b903fab339cdc0a869210915d6288eafbda97886dabd2b03eee"
EXPORT = "74393045c2368f0692ecdcbeb43fbf3de4920678de208ac3def01f40abeff546"


def check(ok, message):
    if not ok:
        raise SystemExit(message)


def checked(path, expected):
    check(path.is_file() and not path.is_symlink(), f"Missing or unsafe file {path}")
    data = path.read_bytes()
    check(hashlib.sha256(data).hexdigest() == expected, f"Unexpected bytes in {path}")
    return data


def revision():
    path = Path("/snap/opaca/current").resolve()
    check(path.name == "x6", "Expected installed x6")
    checked(path / "usr/bin/opaca", X6)


def prepare(home):
    crash = Path((EVIDENCE / "recovery-path").read_text().strip())
    project = checked(crash, PROJECT)
    image = checked(ROOT / "fixtures/pair0.png", IMAGE)
    folder = Path(tempfile.mkdtemp(prefix="Opaca-recovery-", dir=home))
    recovery = Path(tempfile.mkdtemp(prefix=".opaca-recovery-", dir=folder)) / "previous.opaca"
    for path, data in [(recovery, project), (folder / "pair0.png", image)]:
        path.write_bytes(data)
        path.chmod(0o600)
    return folder, recovery


def identity(path):
    stat = path.lstat()
    return stat.st_dev, stat.st_ino, stat.st_ctime_ns, stat.st_mode


def verify(folder, recovery, before):
    checked(recovery, PROJECT)
    checked(folder / "pair0.png", IMAGE)
    saved = folder / "recovered.opaca"
    check(saved.is_file() and not saved.is_symlink() and saved.stat().st_mode & 0o777 == 0o600,
          f"Check saved project and permissions at {saved}")
    check(json.loads(saved.read_bytes()) == json.loads(recovery.read_bytes()),
          "Recovered project changed. Preserve it for inspection.")
    blocked = folder / "occupied.png"
    checked(blocked, IMAGE)
    check(identity(blocked) == before, "The occupied file was modified or replaced")
    checked(folder / "verified.png", EXPORT)
    check(set(folder.iterdir()) == {recovery.parent, saved, blocked, folder / "pair0.png",
                                    folder / "verified.png"}, "Unexpected files in the test folder")


def wait_for_save(folder):
    saved = folder / "recovered.opaca"
    while not saved.exists():
        print(f"Use Ctrl+Shift+S. Browse to the folder below and enter the filename in Name.\n{saved}")
        input("After Saved, press Enter here to check the folder. ")
        if not saved.exists():
            print("No saved project here. Check the folder and try Save As again.")
    checked(saved, PROJECT)
    print("Saved project verified in the test folder.", flush=True)


def retry(folder):
    check(folder.parent == Path.home() and folder.name.startswith("Opaca-recovery-")
          and folder.is_dir() and not folder.is_symlink(), "Expected the active test folder")
    backups = list(folder.glob(".opaca-recovery-*/previous.opaca"))
    check(len(backups) == 1, "Expected one recovery file")
    checked(backups[0], PROJECT)
    checked(folder / "pair0.png", IMAGE)
    blocked = folder / "occupied.png"
    checked(blocked, IMAGE)
    before = identity(blocked)
    print("Keep your current editor open. Dismiss Copy exported with Close.")
    wait_for_save(folder)
    # Keep the first helper's occupied file intact. Use a separate disposable name.
    late = Path(tempfile.mkdtemp(prefix="Opaca-collision-", dir=folder.parent)) / "retry.png"
    check(not late.exists() and not late.is_symlink(), "Retry name already occupied. Stop.")
    print(f"Ctrl+Shift+E. Browse to the folder and enter the filename shown below\n{late}")
    input("STOP at review. Before approving, press Enter here. ")
    with late.open("xb") as stream:
        stream.write(checked(folder / "pair0.png", IMAGE))
    marker = identity(late)
    print("Approve the reviewed blackout. Expect Action stopped and No export committed.")
    check(input("Did you see that error? [y/N] ").lower().strip() in {"yes", "y"},
          "Stop and keep all files for inspection.")
    checked(late, IMAGE)
    check(identity(late) == marker and identity(blocked) == before, "A test file changed")
    print(f"""PASS late collision. Dismiss the error and continue at step 6 in the FIRST terminal.
Browse to the original folder and select the existing file for the existing-file test
{blocked}
Then use this fresh path for step 7
{folder / 'verified.png'}
Answer the first script based on the two refusals you actually saw, including this retry.
Keep all files and send both outputs.""")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--retry", type=Path, help="Active test folder after a wrong-folder export")
    args = parser.parse_args()
    revision()
    if args.retry:
        retry(args.retry)
        return
    check(subprocess.run(["pgrep", "-x", "opaca"], stdout=subprocess.DEVNULL).returncode == 1,
          "Close all Opaca windows before starting")
    folder, recovery = prepare(Path.home())
    blocked = folder / "occupied.png"
    print(f"""Keep this terminal open. Test folder {folder}
1. Browse to the folder and select this original
{folder / 'pair0.png'}
2. Check the blackout, then follow the Save As prompt.""", flush=True)
    app = subprocess.Popen(["snap", "run", "opaca", str(recovery)])
    wait_for_save(folder)
    print(f"""3. Press Ctrl+Shift+E. Browse to the folder and enter the filename shown below
{blocked}
4. STOP at the review window. Check the blackout. Do NOT approve yet.""", flush=True)
    input("With review open, switch to this terminal and press Enter. ")
    check(app.poll() is None, "Opaca closed before review")
    checked(folder / "pair0.png", IMAGE)
    with blocked.open("xb") as stream:
        stream.write(checked(ROOT / "fixtures/pair0.png", IMAGE))
    before = identity(blocked)
    print(f"""5. The test created a competing file. Approve the reviewed blackout now.
Expect Action stopped with 'No export committed'. Dismiss it.
6. Press Ctrl+Shift+E again. Select the same occupied path
{blocked}
Only for this disposable file, confirm Replace if the chooser asks.
Expect Opaca to reject the existing file BEFORE review. Dismiss the error.
7. Export once more with Ctrl+Shift+E to this fresh path
{folder / 'verified.png'}
Check the blackout, approve, close the success message and quit with Ctrl+Q.
If anything differs, stop, quit and report what happened.""", flush=True)
    check(app.wait() == 0, "Editor exited abnormally")
    revision()
    verify(folder, recovery, before)
    print("PASS recovery data, saved project, untouched occupied file and new export")
    check(input("Did Opaca show both expected refusals in order? [y/N] ").strip().lower()
          in {"yes", "y"}, "Refusals unconfirmed. Keep this folder for review.")
    print("PASS tester confirmed both export refusals")


if __name__ == "__main__":
    main()
