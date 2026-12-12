/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// Builds the napi addon into js/stylex_oxc.node, and the flow_blank tool the Flow tests use.
//   node scripts/build.cjs [--lto]
// The default is cargo's release profile, which tests and CI use. --lto (`yarn build:lto`) builds
// the addon users get: the `addon` profile (release with fat LTO, Cargo.toml), about 6% faster per
// file and slower to build. Release builds and benchmarks of the shipped addon use it.

const fs = require('node:fs');
const path = require('node:path');
const { ADDON_LIB, cargo, root, skippedByWorkspaceFanOut, targetDir } = require('./cargo.cjs');

const lto = process.argv.slice(2).includes('--lto');
if (skippedByWorkspaceFanOut(lto ? 'build:lto' : 'build')) process.exit(0);

let status;
if (lto) {
  // As a cdylib only: rustc skips LTO when the crate also builds as an rlib, the crate type
  // tests link.
  status = cargo(['rustc', '--profile', 'addon', '-p', 'stylex_oxc', '--crate-type', 'cdylib']);
  if (status === 0) status = cargo(['build', '--release', '-p', 'flow_blank']);
} else {
  status = cargo(['build', '--release', '-p', 'stylex_oxc', '-p', 'flow_blank']);
}
if (status !== 0) process.exit(status);

const out = path.join(root, 'js', 'stylex_oxc.node');
fs.copyFileSync(path.join(targetDir(), lto ? 'addon' : 'release', ADDON_LIB), out);
console.log(`built ${path.relative(process.cwd(), out)}${lto ? ' (LTO)' : ''}`);
