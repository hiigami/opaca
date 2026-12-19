#!/bin/bash
# Run at the repository root. Only synthetic outputs are produced.
set -euo pipefail
mkdir -p evidence .local-build
python3 tools/fixtures.py --large
qpdf --check fixtures/invoice.pdf
qpdf --check fixtures/traps.pdf
sha256sum fixtures/* > .local-build/originals.sha256
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked 2>&1 | tee evidence/clippy.log
cargo clippy --workspace --all-targets --locked --features gui-test
cargo test --workspace --locked 2>&1 | tee evidence/tests.log
cargo build --release --locked --features gui-test
tools/check-gui.sh both
{
    python3 tools/recipient.py
    cargo run --release --locked --example recipient
} 2>&1 | tee evidence/recipient.log
cargo build --release --locked
# Desktop services can retain the pipe after the test exits, leaving tee
# waiting indefinitely. Follow the test process's own exit status.
tools/installed.sh > evidence/install.log 2>&1 || {
    result=$?
    cat evidence/install.log
    exit "$result"
}
cat evidence/install.log
sha256sum --check --quiet .local-build/originals.sha256
echo 'Original fixture hashes unchanged'
python3 tools/performance.py evidence/gui-{x11,wayland}.log
