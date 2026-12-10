#!/usr/bin/env bash
# The oxs merge gate: release build, cargo test, and the package tests with stable test ids.
#   tools/gate/gate.sh [--out DIR]
# Writes passing.txt, scoreboard.md and status.json to DIR (default .gate/ in this package).
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "${OXS_GATE_PKG:-$here/../..}"
exec node "$here/gate.cjs" "$@"
