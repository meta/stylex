#!/usr/bin/env bash
# Builds #2008's addon (meta/stylex feat/stylex-rust-port) for the benchmark, in its own
# worktree and cargo target dir so it never shares artifacts with this package.
#   tools/bench/build-b.sh [<ref>=upstream/feat/stylex-rust-port]
# Makes .bench/b (a detached worktree) and .bench/b-target. #2008 pins its own toolchain
# (rust-toolchain.toml), so rustup must have it.
set -euo pipefail
pkg="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ref=${1:-upstream/feat/stylex-rust-port}
wt="$pkg/.bench/b"
if [ ! -e "$wt" ]; then
  git -C "$pkg" worktree add --detach "$wt" "$ref"
fi
repo="$(git -C "$pkg" rev-parse --show-toplevel)"
# #2008's JS entry needs @babel/code-frame. Reuse this checkout's install.
[ -e "$wt/node_modules" ] || ln -s "$repo/node_modules" "$wt/node_modules"
cd "$wt/packages/@stylexjs/rust-plugin"
CARGO_TARGET_DIR="$pkg/.bench/b-target" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-16}" nice -n 10 node scripts/build.cjs
echo "built $wt/packages/@stylexjs/rust-plugin/native"
