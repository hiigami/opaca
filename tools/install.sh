#!/bin/bash
set -euo pipefail
exec python3 -B tools/install.py "$@"
