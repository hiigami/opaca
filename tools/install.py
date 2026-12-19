"""Local install and ownership checks. Never execute a previously installed binary."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from icons import APP_ID, SIZES, generate

prefix = Path(os.environ.get("PREFIX") or Path.home() / ".local")
if not prefix.is_absolute() or any(c in str(prefix) for c in '"%`$\\\n\r\t'):
    sys.exit("Choose a simple absolute install prefix.")

binary = Path("bin/opaca-redact")
desktop = Path(f"share/applications/{APP_ID}.desktop")
theme = Path("share/icons/hicolor")
receipt = Path("share/opaca-redact/installed.json")
icons = [theme / f"{n}x{n}/apps/{APP_ID}.png" for n in SIZES]
files = [binary, desktop, *icons]


def entry():
    command = f'"{prefix / binary}" %f'
    details = (
        "Comment=Redact sensitive information in PDFs and images\n"
        "Comment[es]=Oculta datos confidenciales en archivos PDF e imágenes\n"
        f"TryExec={prefix / binary}\n"
        "MimeType=application/pdf;image/png;image/jpeg;\n"
    )
    return (f"[Desktop Entry]\nType=Application\nName=Opaca\n{details}"
            f"Exec={command}\nIcon={APP_ID}\nCategories=Graphics;\nStartupNotify=true\n")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def hashes(root):
    return {str(p): digest(root / p) for p in files}


def check(condition):
    if not condition:
        sys.exit("Unrecognized or modified installation. Preserve it and use a dedicated PREFIX.")


def existing():
    for rel in [*files, receipt]:
        path = prefix / rel
        check(all(not p.is_symlink() for p in path.parents))
        check(not path.is_symlink())
        check(not path.exists() or path.is_file())
    if (prefix / receipt).exists():
        check(all((prefix / f).is_file() for f in files))
        check(json.loads((prefix / receipt).read_text()) == hashes(prefix))
        return True
    check(not any((prefix / f).exists() for f in files))
    return False


def install():
    subprocess.run(["cargo", "build", "--release", "--locked"], check=True)
    target = Path(os.environ.get("CARGO_TARGET_DIR", "target"))
    with TemporaryDirectory() as tmp:
        stage = Path(tmp)
        (stage / desktop).parent.mkdir(parents=True)
        (stage / desktop).write_text(entry())
        list(generate(stage / theme))
        (stage / binary).parent.mkdir()
        (stage / binary).write_bytes((target / "release/opaca-redact").read_bytes())
        (stage / receipt).parent.mkdir()
        (stage / receipt).write_text(json.dumps(hashes(stage)))
        existing()
        for rel in [binary, *icons, desktop, receipt]:
            dst = prefix / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            with TemporaryDirectory(dir=dst.parent) as local:
                new = Path(local) / dst.name
                new.write_bytes((stage / rel).read_bytes())
                new.chmod(0o755 if rel == binary else 0o644)
                new.replace(dst)


if sys.argv[1:] == ["uninstall"]:
    if existing():
        for name in [desktop, *icons, binary, receipt]:
            (prefix / name).unlink()
elif not sys.argv[1:]:
    install()
else:
    sys.exit("Usage: tools/install.sh [uninstall]")
