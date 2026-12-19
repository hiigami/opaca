"""Guided, synthetic checks for an installed strict Opaca snap."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from PIL import Image

ROOT = Path(__file__).resolve().parents[1]


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def check_project(path, source_digest, box):
    require(path.is_file() and not path.is_symlink(), f"Missing {path}. Check the save folder.")
    require(path.stat().st_mode & 0o077 == 0, "Private project permissions too broad")
    data = json.loads(path.read_bytes())
    require(bytes(data["doc"]["hash"]) == source_digest, "Wrong project source")
    edits = data["states"][data["cursor"]]
    require(len(edits) == 1 and edits[0]["page"] == 0 and edits[0]["style"] is None
            and edits[0]["area"] == dict(zip("xyrb", box)) and edits[0]["pad"] == 0,
            "Expected exactly one active blackout at the specified coordinates")


def check_png(path, box, photo):
    require(path.is_file() and not path.is_symlink(), f"Missing {path}. Check the export folder.")
    with Image.open(path) as im:
        size = (900, 1200) if photo else (360, 180)
        require(im.format == "PNG" and im.size == size and im.mode == "RGB"
                and not im.info and im.n_frames == 1, "Unexpected PNG format or metadata")
        require(im.crop(box).getextrema() == ((0, 0),) * 3, "Incomplete blackout")
        if photo:
            require(min(im.getpixel((box[0] - 1, box[1]))) > 150, "Unexpected mask margin")
            for y in (120, 500, 700):
                region = im.crop((80, y, 800, y + 80)).convert("L")
                require(sum(region.histogram()[:100]) > 500, "Missing upright text landmark")
        else:
            # The fixture is white apart from the red rectangle and one transparent pixel.
            expected = Image.new("RGB", size, "white")
            expected.paste("black", box)
            require(im.tobytes() == expected.tobytes(), "Unexpected exterior pixels")


def output_path(path, photo):
    # Both exports default to the same name. Only accept it when the
    # dimensions and full fixture checks identify the requested output.
    default = path.with_name("redacted-copy.png")
    if not path.exists() and default.is_file() and not default.is_symlink():
        with Image.open(default) as image:
            if image.size == ((900, 1200) if photo else (360, 180)):
                return default
    return path


def launch(path, instructions):
    print(instructions, flush=True)
    subprocess.run(["snap", "run", "opaca", str(path)], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--resume", type=Path, help="Existing Opaca-images test folder")
    args = parser.parse_args()
    current = Path("/snap/opaca/current")
    revision = current.resolve()
    manifest = revision / "meta/snap.yaml"
    require(manifest.is_file(), "Install Opaca first")
    require("confinement: strict" in manifest.read_text().splitlines(),
            "Expected a strict snap")
    listing = subprocess.check_output(["snap", "list", "opaca"], text=True,
                                      env={**os.environ, "LC_ALL": "C"})
    print(listing, flush=True)
    row = listing.splitlines()[-1].split()
    require(len(row) >= 6 and row[0] == "opaca" and row[2] == revision.name
            and not {"devmode", "classic", "disabled"}.intersection(row[-1].split(",")),
            "Check the active revision and confinement mode")
    subprocess.run(["snap", "run", "opaca", "--probe"], check=True)
    require(all((ROOT / "fixtures" / f).is_file() for f in ("pair0.png", "phone.jpg")),
            "Run python3 tools/fixtures.py first")
    folder = args.resume or Path(tempfile.mkdtemp(prefix="Opaca-images-", dir=Path.home()))
    require(folder.is_dir() and not folder.is_symlink() and folder.name.startswith("Opaca-images-")
            and folder.resolve().parent == Path.home().resolve(), "Expected a home image test folder")
    folder = folder.resolve()
    print("Close any existing Opaca windows before testing. Test folder", folder, flush=True)
    for name, box in [("pair0.png", (20, 30, 170, 100)), ("phone.jpg", (80, 290, 480, 390))]:
        source = folder / name
        fixture = ROOT / "fixtures" / name
        if not source.exists():
            with source.open("xb") as dst:
                dst.write(fixture.read_bytes())
        require(not source.is_symlink() and source.is_file()
                and source.read_bytes() == fixture.read_bytes(), f"Unexpected source {source}")
        digest = hashlib.sha256(fixture.read_bytes()).digest()
        project = folder / (source.stem + ".opaca")
        output = folder / (source.stem + "-copy.png")
        if not project.exists():
            launch(source, f"Press Ctrl+B. Left, top, right, bottom = {box}. Apply. "
                   f"Ctrl+S. Replace the entire name with\n{project}\nWait for Saved, then Ctrl+Q.")
        check_project(project, digest, box)
        photo = name == "phone.jpg"
        existing = output_path(output, photo)
        if args.resume and existing.exists():
            check_png(existing, box, photo)
            print("Existing output verified, skipping launch for", name, existing)
            continue
        reopen = project
        if name == "pair0.png":
            # Model the on-disk state after an interrupted update, without killing the editor.
            recovery = Path(tempfile.mkdtemp(prefix=".opaca-recovery-", dir=folder))
            reopen = recovery / "previous.opaca"
            shutil.copyfile(project, reopen)
            reopen.chmod(0o600)
        launch(reopen, f"Locate the original {source}\nCheck the black box. "
               f"Ctrl+Shift+E. Replace the entire output name with\n{output}\n"
               "Review, approve, then quit with Ctrl+Q.")
        check_project(reopen, digest, box)
        require(hashlib.sha256(source.read_bytes()).digest() == digest, "Original changed")
        check_png(output_path(output, photo), box, photo)
        require(current.resolve() == revision, "Snap revision changed during testing")
        print("PASS", name, "project, reopen, original bytes, orientation, mask and PNG checks")


if __name__ == "__main__":
    main()
