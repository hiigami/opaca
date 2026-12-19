# Security and privacy

Opaca 0.1.0 is a development build. Use synthetic inputs until the release
checks in [STATUS.md](STATUS.md) pass for the distributed revision.

## Reporting a problem

Stop using a suspect export and keep it private. Record the Opaca version,
snap revision, OS, desktop session, observed behavior and steps using a
synthetic document. Omit original files, project history, replacement text,
sensitive filenames and desktop screenshots. Do not post confidential
material in public issues.

The planned reporting channel is GitHub private vulnerability reporting
for `hiigami/opaca`. It is pending activation. Before distribution, verify
that a non-maintainer can open the private report form and replace this
notice with the verified link.

## What to protect

Treat document bytes, projects, undo history, recovery files, search queries
and previews as private. Projects are unencrypted. Use a folder you control.
The home interface grants access beyond files selected in the chooser.
Review the recipient copy separately. Blackouts cover selected pixels only.
Scans, visible repetitions and contextual clues need independent inspection.

The parser receives document bytes over a pipe. Landlock, seccomp and resource
limits restrict the worker. Snap confinement also applies to the editor.
Desktop portals, GTK image loaders and the recipient's viewer are separate
components. A successful parser probe alone cannot qualify those components.

## Experimental edge scope

Use only generated fixtures or other trusted synthetic files. Do not open
unsolicited PDFs or use the candidate to share confidential documents.
The first edge target is Ubuntu 26.04 LTS amd64 on GNOME Wayland.
The [release record](STATUS.md) tracks unresolved native issues.

Opaca reads original documents locally and sends bytes to its parser.
PNG and JPEG input use the image crate and a separate JPEG validation step.
PDF page rendering uses Poppler GLib with Cairo. JBIG2 images and sampled
functions can reach that renderer. The worker limits reduce exposure but
cannot guarantee safe handling of malicious files.

GTK also decodes UI assets. The GNOME content provider's Glycin policy
omits nested Bubblewrap in snap confinement. Its extra seccomp filter
can fail to load without stopping the loader. Keep the snap restrictions
in place. Recheck the loader whenever the GNOME provider changes or a
new image input path is introduced. Keep untrusted document bytes out
of GTK image decoders, including previews and drag and drop.

## Release checks

1. Review the locked Rust graph against current RustSec advisories, including
   transitive dependencies. Record versions, exceptions and any pending fixes.
   With cargo-audit installed, run `cargo audit`. Use `cargo tree -i NAME`
   to locate affected callers. Recheck after changing the lockfile.
2. Record the installed base, GNOME and Mesa revisions. Match native libraries
   by build ID or upstream provenance against Ubuntu security notices.
   A host package update alone does not update a content snap.
3. From a clean checkout run `tools/verify.sh`. Run the installed checks in
   [snap/README.md](snap/README.md) on the exact candidate. Review security
   denials before considering any new permission.
4. Block promotion for unreviewed security advisories affecting the distributed
   runtime, failed redaction checks, disclosure of private data or isolation
   regressions. Rebuild and repeat qualification after security fixes.
5. Keep matching source, notices, checksums and test evidence for each
   published revision. Recheck shared runtime updates independently.
