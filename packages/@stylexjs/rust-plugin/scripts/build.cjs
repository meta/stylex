/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// Builds the napi addon into js/stylex_oxc.node, and the flow_blank tool the Flow tests use.
//   node scripts/build.cjs [--lto]
//   node scripts/build.cjs --target <triple> [--zig]
// The default is cargo's release profile, which tests and CI use. --lto (`yarn build:lto`) builds
// the addon users get: the `addon` profile (release with fat LTO, Cargo.toml), about 6% faster per
// file and slower to build. Release builds and benchmarks of the shipped addon use it.
// --target builds only the LTO addon, for that target. The publish workflow uses it for the
// prebuilt packages (scripts/npm-packages.cjs). --zig cross-links with cargo-zigbuild, against
// glibc 2.17 for the Linux gnu targets.

const fs = require('node:fs');
const path = require('node:path');
const { addonLib, cargo, root, skippedByWorkspaceFanOut, targetDir } = require('./cargo.cjs');

const argv = process.argv.slice(2);
const at = argv.indexOf('--target');
const target = at === -1 ? null : argv[at + 1];
const lto = target != null || argv.includes('--lto');
if (at !== -1 && (target == null || target.startsWith('-'))) {
  console.error('usage: node scripts/build.cjs --target <triple> [--zig]');
  process.exit(1);
}
if (skippedByWorkspaceFanOut(lto ? 'build:lto' : 'build')) process.exit(0);

let status;
if (target != null) {
  const zig = argv.includes('--zig');
  const glibc = zig && target.endsWith('-linux-gnu') ? '.2.17' : '';
  // musl links the C runtime statically by default, which rules out a cdylib. MSVC links it
  // dynamically by default, which needs the Visual C++ Redistributable on the user's machine.
  const crt = target.endsWith('-musl') ? '-crt-static' : target.endsWith('-msvc') ? '+crt-static' : null;
  const env = crt != null ? { RUSTFLAGS: [process.env.RUSTFLAGS, `-Ctarget-feature=${crt}`].filter(Boolean).join(' ') } : {};
  const args = ['rustc', '--profile', 'addon', '--locked', '-p', 'stylex_oxc', '--target', target + glibc, '--crate-type', 'cdylib'];
  status = cargo(args, env, zig ? 'cargo-zigbuild' : 'cargo');
} else if (lto) {
  // As a cdylib only: rustc skips LTO when the crate also builds as an rlib, the crate type
  // tests link.
  status = cargo(['rustc', '--profile', 'addon', '-p', 'stylex_oxc', '--crate-type', 'cdylib']);
  if (status === 0) status = cargo(['build', '--release', '-p', 'flow_blank']);
} else {
  status = cargo(['build', '--release', '-p', 'stylex_oxc', '-p', 'flow_blank']);
}
if (status !== 0) process.exit(status);

const out = path.join(root, 'js', 'stylex_oxc.node');
const built = target != null ? path.join(targetDir(), target, 'addon', addonLib(target)) : path.join(targetDir(), lto ? 'addon' : 'release', addonLib());
fs.copyFileSync(built, out);
console.log(`built ${path.relative(process.cwd(), out)}${target != null ? ` for ${target}` : ''}${lto ? ' (LTO)' : ''}`);
