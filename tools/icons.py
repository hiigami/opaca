"""Generate Opaca's embedded and installed icons from the same full canvas."""
import hashlib
from pathlib import Path
import subprocess
import sys
from PIL import Image, ImageDraw

MASTER = Path("artwork/opaca-ink-ribbon-green.png")
DIGEST = "6598ca01f317e40fadaeb23910062a5c3b6f4f05480d2702c94377c773bc9113"
APP_ID = "io.snapcraft.opaca"
SIZES = (32, 48, 64, 128, 256, 512)


def generate(root):
    if hashlib.sha256(MASTER.read_bytes()).hexdigest() != DIGEST:
        raise SystemExit("Unexpected Opaca artwork")
    with Image.open(MASTER) as image:
        # Keep the Linux launcher's rounded corners. Only the alpha channel changes.
        mask = Image.new("L", image.size)
        ImageDraw.Draw(mask).rounded_rectangle((0, 0, image.width-1, image.height-1),
                                               radius=image.width // 5, fill=255)
        for size in SIZES:
            name = Path(f"{size}x{size}/apps/{APP_ID}.png")
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            scaled = image.resize((size, size), Image.Resampling.LANCZOS)
            scaled.putalpha(mask.resize(scaled.size, Image.Resampling.LANCZOS))
            scaled.save(path)
            yield name


if __name__ == "__main__":
    out = Path(sys.argv[1])
    files = "".join(f"<file>{name}</file>" for name in generate(out))
    xml = out / "opaca.gresource.xml"
    xml.write_text('<gresources><gresource prefix="/io/snapcraft/opaca/icons">'
                   + files + '</gresource></gresources>')
    subprocess.run(["glib-compile-resources", xml, "--sourcedir", out,
                    "--target", out / "opaca.gresource"], check=True)
