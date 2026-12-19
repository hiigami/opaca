# Opaca distribution notes

Opaca's original code is licensed under GPL-3.0-only. See [LICENSE](LICENSE).
The application license does not replace the licenses of its dependencies.

## Rust

The build collects the license and notice files for the locked target dependency
graph in `usr/share/doc/opaca/rust-notices.txt`. Some packages offer multiple
licenses. The accompanying `rust-inventory.json` identifies the target graph,
license expressions, registry archive digests and dependency edges. Retain the supplied terms, attribution and exceptions.

## Native runtime

Opaca links Poppler GLib (Ubuntu's Poppler copyright file lists GPL-2 or GPL-3),
GTK 4 and libadwaita (LGPL), Cairo, Pango, Fontconfig, libseccomp, zlib and
libjpeg. The GNOME platform and base supply shared components. DejaVu fonts
include Bitstream Vera terms. Review the copyright files for the specific
versions in the build, platform and base. The Rust bindings and native
libraries can have different terms.

The snap builds Pango 1.58.3 from the unmodified [GNOME source
archive](https://download.gnome.org/sources/pango/1.58/pango-1.58.3.tar.xz).
It loads the shared libraries from `usr/lib/opaca-pango`. Retain Pango's
COPYING file, LGPL-2.1 text, upstream source and the Snapcraft build
instructions. Rebuild the Pango part to replace these libraries.

The snap stages Poppler encoding data separately. Its BSD, MIT, GPL and
AGPL terms are recorded in `usr/share/doc/opaca/poppler-data-copyright`.
Include the matching data source in the redistribution review.

## Before redistribution

Inventory the actual snap contents, including any staged libraries and data.
Retain their copyright notices and license texts. Review the rights to the
artwork and contributions. Provide matching corresponding source, patches,
build and installation scripts for the covered software in each distributed
revision under the applicable terms. Document source access alongside the
binary download. This checklist alone does not satisfy those obligations.

## Assemble a source candidate

For the 0.1.0 test build the data source is Ubuntu
`poppler-data 0.4.12-1build1`. Obtain its .dsc, Debian tarball and three
upstream archives from the Ubuntu archive. Confirm that version against the
actual staged data before every release. From the repository root run
`snap/source-bundle.sh DIRECTORY-OF-SOURCE-FILES opaca-source.tar.gz PATH-TO-PANGO-ARCHIVE`.
The script checks the pinned source descriptor digest and its archive
checksums, vendors the locked Rust graph and creates an offline Cargo
configuration. Review the archive listing before distributing it.

After extraction run `cargo build --offline --locked --release` in
`opaca-source` with the native prerequisites in README.md. The vendored
sources do not replace the native SDK or a Snapcraft provider. The snap
recipe specifies the base and content providers. Record their revisions
and provide the build scripts, toolchain details, license texts and
corresponding source for components actually distributed with the binary.
