# Opaca verification

## Wayland-first edge scope · 2026-12-18

**Hold publication.** The test target is Ubuntu 26.04 LTS amd64 with
GNOME Wayland. Use trusted synthetic documents only. Ubuntu 24.04
Wayland remains a secondary target. Xwayland detection was inconclusive.
Neither Xwayland nor native Xorg is required for this edge scope.

The local 0.1.0 x6 candidate uses core26 revision 848, gnome-core26
revision 40 and mesa-2604 revision 123. Its snap SHA-256 is
`fa5eba3f0856905a4af0433731581322e4524b91e98b76bc59d80b02ae57af7b`.
The build used Snapcraft 9.3 with LXD and bundled Pango 1.58.3.
No Store install or refresh has been qualified.

### Completed checks

- 42 Rust tests passed normally and with openat2 denied. Strict snap
  probes checked Landlock, seccomp and inherited descriptor closure.
  The editor had an enforced AppArmor profile and no network plug.
- Installed Wayland tests covered PDF, transparent PNG and rotated JPEG
  projects, saved undo and redo, accented text, reference exports and
  single-instance activation. A native interruption test generated the
  retained project that the installed editor reopened. Existing files
  survived collisions before and during review. Local rollback passed
  x6 → x5 → x6. These tests do not simulate a power failure.
- The maintainer confirms development with Codex and generation of the
  artwork with ChatGPT specifically for Opaca. The source master, six
  regenerated icons and complete compiled icon resource matched the
  build inputs or installed x6 executable. Packaged license files and
  inventory matched the supplied source. See [notices](THIRD_PARTY_NOTICES.md).

### M8 security assessment

**Concern.** No redaction loss was observed on these fixtures. These
results do not demonstrate safe handling of untrusted documents.

- The Opaca lockfile had no vulnerability matches among 151 packages
  against the [December 18 RustSec snapshot](https://github.com/RustSec/advisory-db/commit/5d94d31d658764648610f41b095c1408ac29fa34).
  Bincode and ttf-parser remain unmaintained. Keep the IPC limits and
  track replacements. Refresh the scan when dependencies change.
- Poppler GLib in this runtime selects Cairo. No Opaca rendering call
  uses Splash. The [JBIG2 bitmap](https://git.launchpad.net/ubuntu-cve-tracker/plain/active/CVE-2019-9543),
  [JBIG2 text](https://git.launchpad.net/ubuntu-cve-tracker/plain/active/CVE-2019-9545)
  and [sampled function](https://ubuntu.com/security/CVE-2026-93311)
  advisories are deferred on Ubuntu 26.04. The worker can receive these
  features. Limits on filesystem access, syscalls, time and memory contain
  risk without correcting the parser. No input filter was added to x6.
- Keep [Cairo glyph loading](https://git.launchpad.net/ubuntu-cve-tracker/plain/active/CVE-2017-7475),
  [scan conversion](https://git.launchpad.net/ubuntu-cve-tracker/plain/active/CVE-2018-18064)
  and [font finalization](https://ubuntu.com/security/CVE-2025-50422)
  open. Cairo 1.18.6 alone does not establish patch status. Affected
  paths may cause crashes. No claim of exploitability in Opaca is made.
- The [GNOME SDK recipe](https://github.com/ubuntu/gnome-sdk/blob/6fd19078c3fa4806bf6f82625c9a6be1028fc76a/snapcraft.yaml#L611-L650)
  selects Glycin 2.2.1 and GdkPixbuf 2.44.8. The [provider patch](https://github.com/ubuntu/gnome-sdk/blob/6fd19078c3fa4806bf6f82625c9a6be1028fc76a/patches/glycin-snap-no-sandbox.patch)
  skips nested Bubblewrap inside snaps, clears most environment variables,
  and requests no-new-privileges and a seccomp filter. Filter installation
  can fail without stopping the loader. The startup warning alone tells
  us neither whether that filter loaded nor what rules it applied.
- **Installed blank-editor loader check passed** on x6 with GNOME
  revision 40. The tester observed the enforced `snap.opaca.opaca`
  AppArmor label and seccomp mode 2 on both processes. Opaca had two
  filters and NoNewPrivs 0. Its glycin-image-rs child had three filters
  and NoNewPrivs 1. This supports an additional filter on that child.
  It does not establish the rules, nested Bubblewrap isolation, or the
  state of other loaders. No matching kernel denial or filter failure
  was found in the available journal for this launch at 22:07 CST.
  Keep existing permissions. Repeat after provider or loader changes.
- In four private Wayland traces of the extracted editor, glycin-image-rs
  started once per launch, including an empty window. In each document
  case it started before the original was opened. The PDF, PNG and JPEG
  then went through separate Opaca parser processes. The traces used
  host loader executables outside snapd. They cannot establish installed
  filter state or exclude further decoding by GTK and desktop helpers.
  The direct UI image paths use a bundled resource and memory textures.
  Review any future code passing document data to desktop image loaders.
- A separate scan of the [Glycin 2.2.1 upstream lockfile](https://gitlab.gnome.org/GNOME/glycin/-/blob/2.2.1/Cargo.lock)
  found three serde_json advisories. All reverse paths lead to the
  benchmark package through criterion. Do not count them as confirmed
  loader vulnerabilities. Check [rustix](https://rustsec.org/advisories/RUSTSEC-2026-0486.html)
  and [Tokio](https://rustsec.org/advisories/RUSTSEC-2026-0386.html)
  against the actual provider build and enabled features. Six maintenance
  warnings remain. Registry withdrawal checks were incomplete. This is
  an upstream dependency screen, not a binary inventory.

### Release decision

The maintainer accepted the residual Poppler, Cairo, Glycin and dependency
risks described above for v0.1.0 experimental edge testing with trusted
synthetic documents only. This limit is guidance for testers. Opaca cannot
detect whether an input is trustworthy. The decision does not cover
production use or promotion to stable.

Verify the public source archive and checksum, private reporting route,
publisher account and release channel before upload. Reassess after any
application or runtime change.
