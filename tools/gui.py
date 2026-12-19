"""Run separate GTK processes and sample resident memory including parsers."""
import os
from pathlib import Path
from subprocess import Popen
import time

root = Path("out")
if root.exists():
    root.rename(f"out-{time.time_ns()}")
root.mkdir()
for phase in ("start", "invoice", "phone", "cycles", "fonts"):
    env = dict(os.environ, OPACA_GUI_TEST=phase)
    if phase == "fonts":
        from shutil import copyfile
        fonts = root.resolve() / "font-test"
        fonts.mkdir()
        for src, dst in [("Sans", "fallback"), ("Serif", "regular"), ("Sans-Bold", "bold")]:
            copyfile(f"/usr/share/fonts/truetype/dejavu/DejaVu{src}.ttf", fonts / f"{dst}.ttf")
        config = root.resolve() / "fonts.conf"
        config.write_text(f"<fontconfig><dir>{fonts}</dir><cachedir>{fonts.parent}/font-cache</cachedir></fontconfig>")
        env["FONTCONFIG_FILE"] = str(config)
    peak = peak_ui = peak_workers = 0
    start = time.monotonic()
    timeout = 150 + int(env.get("REDACTION_CYCLES", 24)) if phase == "cycles" else 150
    with Popen(["target/release/opaca-redact"],
               env=env) as app:
        try:
            while app.poll() is None and time.monotonic() - start < timeout:
                try:
                    children = set()
                    for thread in Path(f"/proc/{app.pid}/task").iterdir():
                        children.update((thread/"children").read_text().split())
                    def rss(pid):
                        return int(Path(f"/proc/{pid}/statm").read_text().split()[1])*os.sysconf("SC_PAGE_SIZE")
                    ui = rss(app.pid)
                    workers = sum(rss(pid) for pid in children)
                    peak = max(peak, ui+workers)
                    peak_ui = max(peak_ui, ui)
                    peak_workers = max(peak_workers, workers)
                except (FileNotFoundError, ProcessLookupError):
                    pass
                time.sleep(.015)
            assert (root/f"{phase}.passed").exists() and app.poll() == 0, phase
            print(f"{phase} RSS MiB peak={peak/2**20:.1f} UI={peak_ui/2**20:.1f} workers={peak_workers/2**20:.1f}",flush=True)
        finally:
            if app.poll() is None:
                app.terminate()
