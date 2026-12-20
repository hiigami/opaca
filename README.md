# Opaca for Ubuntu

[![Sponsor hiigami on GitHub](https://img.shields.io/badge/Sponsor-%E2%99%A5-ea4aaa?logo=githubsponsors&logoColor=white)](https://github.com/sponsors/hiigami)

Redact sensitive information in PDFs and images

**Experimental prerelease for trusted synthetic documents only.**
Do not open untrusted files or use Opaca for confidential material.
Read the [security assessment](STATUS.md) before testing.
The [v0.1.0 prerelease](https://github.com/hiigami/opaca/releases/tag/v0.1.0)
provides the complete source bundle and SHA-256 checksum.

The editor creates a private project and a separate, rasterized recipient copy. These files serve different purposes.

The first edge target is Ubuntu 26.04 LTS on amd64 with GNOME Wayland.
Ubuntu 24.04 Wayland is a secondary test target. Xwayland is best effort,
and native Xorg is unqualified. The snap retains its X11 interface.

## Snap development

The registered Snap Store name and installed command are both `opaca`.
The local Cargo binary remains `opaca-redact`. See the
[packaging and confinement checks](snap/README.md) before testing the snap.

## Launch

After building, run `target/release/opaca-redact` from an Ubuntu desktop.
The ordinary executable uses system libraries and needs no runtime downloads.

For a clean Ubuntu 26.04 amd64 machine install the distribution packages and build from the project root.

```sh
sudo apt install python3-pil libglib2.0-dev-bin cargo rustc rustfmt rust-clippy build-essential pkg-config \
  libgtk-4-dev libadwaita-1-dev libpoppler-glib-dev libseccomp-dev \
  libcairo2-dev libpango1.0-dev libfontconfig1-dev zlib1g-dev libjpeg-turbo8-dev \
  fonts-dejavu-core fonts-dejavu-mono
cargo build --release --locked
tools/install.sh
```

The desktop entry is **Opaca**. The default prefix is `$HOME/.local`. Use the same absolute `PREFIX` on installation and `tools/install.sh uninstall`. Uninstall checks the installation receipt and removes the executable, desktop entry, icons and receipt. It leaves user documents and projects alone. Use a dedicated prefix if these names are already in use. Rust 1.93 or later is required. A clean build needs access to the crates pinned in Cargo.lock or a populated Cargo cache.

### Upgrading a local installation

Quit Opaca and use the original prefix to update an installation with a matching receipt. If a pre-release installer used a different identity, use its own uninstaller first or choose a separate prefix. The installer refuses to overwrite conflicting or modified files.

- The local binary is `opaca-redact`. The snap command is `opaca`. Both run the parser using the current executable with `--parser`.
- The GTK application ID and local launcher ID are `io.snapcraft.opaca`. Launching again on the same desktop bus presents the editor. A single local PDF, PNG, JPEG or private project argument follows the normal open and unsaved-change checks. The launcher advertises document MIME types. Open private files by path, drop or Ctrl+P. The installer does not set file defaults.
- The project format remains version 1. To migrate an earlier development project or recovery copy, preserve the original and copy it to a private folder with a single `.opaca` suffix replacing `.redact`. Open the copy with Ctrl+P and locate the original document. Verify the edits before using it.
- The maintainer developed Opaca with assistance from Codex and generated the [Ink Ribbon master](artwork/opaca-ink-ribbon-green.png) specifically for Opaca with ChatGPT. The build uses Pillow and GLib to scale the full canvas, apply one rounded alpha mask and embed the same six PNG sizes used by the installer.

## Edit and review

1. Open a local PDF, PNG or JPEG with Ctrl+O or drag it onto the window. Work uses a read-only snapshot. Review white-flattened transparency and all page orientations.
2. Drag a **Blackout** anywhere. Use **Select** to move or resize a box, or drag through mapped text and choose **Cover selection**. Ctrl+F searches exact, uncovered, selectable text. Review the page list before applying one bulk change. Always inspect scans and repeated content manually.
3. Drag with **Replace Text**. Choose the box, padding, foreground, opaque fill, font, size, alignment, weight and baseline. An empty value erases. Check texture and adjacent rules. Blackouts take precedence. Shorten or resize overflowing text before exporting. Adjustments are recorded in history.
4. Ctrl+S writes a private `.opaca` project by default. Ctrl+Shift+S saves under a new name. **Private · Requires original · Unencrypted · Do not share.** The project contains replacement text, including undone values. Use a single lowercase `.opaca` suffix. Existing projects keep their names on Save. Ctrl+P opens it. Open Document also recognizes .opaca files. In Locate Original, browse to the matching PDF, PNG or JPEG and select it. With a document open and the canvas focused, Ctrl+L opens Locate Original again. The desktop file chooser handles its own shortcuts. Ctrl+Z and Ctrl+Shift+Z undo and redo.
5. If you undid all edits, use Redo before exporting. With zero active edits the export dialog defaults to Cancel and the suggested filename starts with `unredacted-copy`. Ctrl+Shift+E prepares an export without requiring a project. Pick a new local `.pdf` for PDF input or `.png` for photos and images. Check the verified pages, edge warnings, overlaps, nearby characters, dimensions and 1:1 view. Select an edit in the list and choose **Back to edit** to adjust that region. Before approval, display each page where blackouts cover replacements, including overlaps created by pixel rounding. Only explicit approval publishes the verified bytes. Stop cancels pending work up to the atomic commit. An export does not save project changes. Open or reveal the result from the success dialog.

Page Up and Page Down navigate. Space-drag pans. Ctrl+wheel zooms at the pointer. Ctrl+B and Ctrl+R open numeric blackout and replacement dialogs. F6 and Shift+F6 cycle through existing regions on the current page, including after reopening. With the canvas focused, arrows move a selected box, Shift increases the step, Enter edits, Ctrl+D duplicates, Delete removes and Escape clears. Ctrl+W closes the document and Ctrl+Q quits the app. The question-mark button shows shortcuts and About Opaca. F1 opens About directly.

## Recovery

- If the original moves or changes, keep the private project. Locate a byte-identical original with Ctrl+L and prepare a fresh review. A changed font or rendering library invalidates review and blanks the editor. Save privately, restart the app, reopen the project and check every replacement.
- Save to a folder you control. Updating a project briefly moves the old file into a private sibling folder named `.opaca-recovery-*`. If the app is interrupted and the usual name is missing, show hidden folders with Ctrl+H, open `previous.opaca` using Ctrl+P, locate the original, and use **Save Project As**. Compare the two projects if both names exist. Recovery files contain the same private history as a project.
- A directory sync warning after commit means the new file is visible but might not survive a power loss. Check the destination before retrying. An interrupted export before commit leaves no named staging file. A different writer's file may occupy the destination.

## Protection and limits

Only approved regions are removed. Nearby text, context, original box widths, replacement text, unmarked copies, OS history, backups and external copies can reveal information. Review every page. The app has no telemetry or persistent document cache. Keep projects and originals local. Desktop choosers, viewers, swap and backups are outside its control.

PDF export rasterizes every visible crop at 300 dpi by default, with 200 and 400 dpi options. This loses selection, search, accessibility structure, vector sharpness, links, live forms and signatures. Files can grow. Photos retain their oriented pixel dimensions. RGB ICC conversion precedes erasure. Untagged images are treated as sRGB. Convert nonstandard PNG color declarations to sRGB first. A small C adapter uses Ubuntu libjpeg-turbo to reject scan warnings, incomplete profiles and extra images before Rust decodes the photo. PNG chunks are checked through IEND. PDF annotation appearances must be static Form streams with valid boxes and painting operators, raw or single Flate without decode parameters, up to 4 MiB decoded. Unsupported profiles, encrypted and dynamic PDFs, detected signatures, animations, optional layers and unsupported appearances are rejected. Use an independently checked flattened copy where necessary. No OCR is performed.

The narrow PDF 1.4 profile allows one catalog, a flat pages tree, page dictionaries with normalized MediaBox and one image resource each, one placement stream per page, and one opaque eight-bit DeviceRGB Flate image per page. Placement is save, scale to the displayed size, paint the sole image, restore. A single classic xref and trailer terminate the file. PNG allows one each of IHDR, IDAT and IEND with RGB8, filter zero, no interlacing and checked CRCs. The recognizer checks exact syntax, stream consumption, canonical compression, offsets, geometry and independent per-page RGB references. Publication uses an unnamed local inode, SHA-256 readback, source recheck and a no-clobber hard link. A directory sync failure after commit requires checking the actual destination.

Limits include 128 MiB of input, 16 MiB per project, 1,000 pages, 20,000 pixels per side, 40 MP per page, 192 MiB of encoded PDF, 1,000 changes, 2,000 edits per state and 30,000 history entries across states. The editor reserves a conservative JSON budget. Use a Linux filesystem supporting O_TMPFILE and hard links. Project updates require Linux file leases and no-clobber rename. They check the prior digest, inode and link count under a directory lock, then recheck the captured file before linking the new copy. Use Save Project As if the filesystem cannot protect updates. Avoid shared folders with untrusted concurrent writers.

The editor uses a page overview and a higher-resolution viewport tile up to 4,096 pixels per side. It repaints masks over both while zooming. Export always uses the selected output resolution. The editor uses a small guard around masks while resampling. Check exact boundaries in the verified pixel view. The Ubuntu build sets a 512 KiB glibc mapping threshold so that freed raster buffers can return to the OS. GTK defaults to the Cairo renderer to avoid first-use graphics pipeline stalls observed on this laptop. An explicit `GSK_RENDERER` setting takes precedence.

The parser receives bytes via pipes, closes inherited descriptors above stderr, clears its environment and applies Landlock read restrictions for fonts and renderer data, an allowlist of system calls, 1.5 GiB address space, 150 CPU seconds, a 180-second supervisor timeout and descriptor limits. It has no destination path. Find sends the query, document identity and current mask bounds without the private replacement history. The probe checks a deliberately inherited descriptor, blocked UDP and denied file reads alongside allowed font access and PDF rendering. Poppler diagnostics stop processing without logging their contents. These checks do not certify kernel isolation or the fidelity of every malformed PDF.

## Verification and maintenance

See [SECURITY.md](SECURITY.md) for safe reporting, dependency checks and release criteria.

For a clean Ubuntu GNOME machine install the additional test tools.

```sh
sudo apt install python3-pil python3-gi qpdf poppler-utils mupdf-tools xvfb xauth \
  xdotool dbus-daemon desktop-file-utils libgtk-3-bin gnome-shell papers
tools/verify.sh
```

This regenerates synthetic fixtures, executes locked checks, opens private Xvfb and GNOME Wayland sessions, compares their exports, runs independent recipient checks, rebuilds the ordinary binary and exercises a temporary installation. Existing `out` directories are archived locally. Keep `out*`, `fixtures`, build caches and all projects out of Git. Screenshots and text results are in `evidence`. The instrumented build injects file choices. The separate installed-app tests use actual GTK dialogs in the ordinary build, once with pointer input and once using only keys.

The performance check fails if warm opens exceed two seconds, p95 reaches 50 ms, heartbeat intervals exceed 150 ms, or the preview cache exceeds 256 MiB. The open/zoom/close test checks source release and compares the median closed RSS of cycles 6–11 with the last six cycles. Growth of 8 MiB or more fails this regression. The default is 24 cycles. Use `REDACTION_CYCLES=168 tools/verify.sh` or `REDACTION_CYCLES=168 tools/physical.sh` for a longer run.

For the optional physical display check, run `tools/physical.sh` after verification in the target GNOME Wayland session. It shows synthetic windows, captures only the app, tests the default renderer, runs recipient checks and restores the ordinary binary. Use `GSK_RENDERER=gl tools/physical.sh` or `GSK_RENDERER=vulkan tools/physical.sh` to check an accelerated backend. Input timings use GTK after-paint. They do not measure hardware keystroke-to-display latency.

System Poppler was chosen for Ubuntu packaging, tested crop and rotation handling, and [positioned text support](https://poppler.freedesktop.org/api/glib/poppler-Poppler-Page.html). The front end uses [gtk4-rs file dialogs](https://gtk-rs.org/gtk4-rs/stable/0.10/docs/gtk4/struct.FileDialog.html), libadwaita and Pango/Cairo. Use [Ubuntu Poppler updates](https://packages.ubuntu.com/resolute-updates/libpoppler-glib8t64) and security updates for GTK, codecs, fonts and the kernel. Rebuild and rerun the suite after updates. Check changed font rendering on reopened projects. No bundled PDFium or runtime font download is needed.

## License

Opaca's original code is licensed under the [GNU General Public License,
version 3 only](LICENSE) (SPDX `GPL-3.0-only`). See the
[third-party distribution notes](THIRD_PARTY_NOTICES.md) for dependency
terms and outstanding source and notice checks.
