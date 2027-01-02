/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

const os = require('node:os');
const path = require('node:path');

const repository = path.resolve(__dirname, '../..');

function targetDir(env = process.env) {
  return env.CARGO_TARGET_DIR
    ? path.resolve(env.CARGO_TARGET_DIR)
    : path.join(repository, 'target');
}

// Build-machine paths a plugin would otherwise embed. Also used by check-binary-paths.cjs.
function buildPaths(env = process.env) {
  const cargoHome = env.CARGO_HOME || path.join(os.homedir(), '.cargo');
  return {
    repository,
    target: targetDir(env),
    cargoHome: path.resolve(cargoHome),
  };
}

// rustc flags that remap those paths. Every cargo run passes the same flags so builds share
// compiled dependencies. Flags and a target dir already in `env` (the PGO build's) are kept.
function rustflags(env = process.env) {
  const flags = env.CARGO_ENCODED_RUSTFLAGS
    ? env.CARGO_ENCODED_RUSTFLAGS.split('\x1f').filter(Boolean)
    : (env.RUSTFLAGS || '').split(/\s+/).filter(Boolean);
  const { target, cargoHome } = buildPaths(env);
  flags.push(
    `--remap-path-prefix=${repository}=stylex`,
    `--remap-path-prefix=${target}=target`,
    `--remap-path-prefix=${cargoHome}=cargo`,
  );
  return flags.join('\x1f');
}

function cargoEnv(extraEnv = {}) {
  const env = {
    ...process.env,
    CARGO_TARGET_DIR: targetDir(),
    CARGO_ENCODED_RUSTFLAGS: rustflags({ ...process.env, ...extraEnv }),
    // mimalloc prints __DATE__ and __TIME__, which C compilers take from SOURCE_DATE_EPOCH. Pin it.
    SOURCE_DATE_EPOCH: process.env.SOURCE_DATE_EPOCH || '0',
    // Deeply nested core tests need more than the default 2 MiB test thread stack.
    RUST_MIN_STACK: process.env.RUST_MIN_STACK || String(16 * 1024 * 1024),
    ...extraEnv,
  };
  delete env.RUSTFLAGS;
  return env;
}

// This package needs a Rust toolchain, so it skips the root scripts that fan out to every
// workspace unless run directly.
function skippedByWorkspaceFanOut(root, what) {
  // npm and yarn set INIT_CWD to where the command started. A fan-out starts at the repo root.
  const plugin = path.basename(root);
  const flag = 'STYLEX_' + plugin.toUpperCase().replaceAll('-', '_');
  const started = process.env.INIT_CWD;
  const fanOut =
    started != null &&
    path.relative(root, path.resolve(started)).startsWith('..');
  if (fanOut && process.env[flag] !== '1') {
    console.log(
      `@stylexjs/${plugin}: skipping ${what} in a workspace-wide run. ` +
        `Run \`yarn workspace @stylexjs/${plugin} ${what}\`, or set ${flag}=1.`,
    );
    return true;
  }
  return false;
}

module.exports = { buildPaths, cargoEnv, skippedByWorkspaceFanOut, targetDir };
