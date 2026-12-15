/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// Generates the per-platform packages in npm/<platform> and lists them as optionalDependencies.
// Runs at release time only, since yarn could not install a checkout that lists unpublished ones.
//   node scripts/npm-packages.cjs <dir>
// <dir> has addon-<platform>/stylex_oxc.node for every platform below.

const fs = require('node:fs');
const path = require('node:path');

const root = path.resolve(__dirname, '..');

const PLATFORMS = {
  'darwin-arm64': ['aarch64-apple-darwin', 'darwin', 'arm64'],
  'darwin-x64': ['x86_64-apple-darwin', 'darwin', 'x64'],
  'linux-arm64-gnu': ['aarch64-unknown-linux-gnu', 'linux', 'arm64', 'glibc'],
  'linux-arm64-musl': ['aarch64-unknown-linux-musl', 'linux', 'arm64', 'musl'],
  'linux-x64-gnu': ['x86_64-unknown-linux-gnu', 'linux', 'x64', 'glibc'],
  'linux-x64-musl': ['x86_64-unknown-linux-musl', 'linux', 'x64', 'musl'],
  'win32-arm64-msvc': ['aarch64-pc-windows-msvc', 'win32', 'arm64'],
  'win32-x64-msvc': ['x86_64-pc-windows-msvc', 'win32', 'x64'],
};

function main() {
  const dir = process.argv[2];
  if (dir == null) {
    console.error('usage: node scripts/npm-packages.cjs <dir with addon-<platform>/stylex_oxc.node>');
    process.exit(1);
  }
  const pkg = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
  const missing = Object.keys(PLATFORMS).filter((p) => !fs.existsSync(path.join(dir, `addon-${p}`, 'stylex_oxc.node')));
  if (missing.length > 0) {
    console.error(`missing addons for ${missing.join(', ')} in ${dir}`);
    process.exit(1);
  }

  fs.rmSync(path.join(root, 'npm'), { recursive: true, force: true });
  for (const [platform, [target, os, cpu, libc]] of Object.entries(PLATFORMS)) {
    const out = path.join(root, 'npm', platform);
    fs.mkdirSync(out, { recursive: true });
    const manifest = {
      name: `${pkg.name}-${platform}`,
      version: pkg.version,
      description: `The ${target} binary for ${pkg.name}.`,
      main: 'stylex_oxc.node',
      files: ['stylex_oxc.node', 'THIRD_PARTY_NOTICES.md'],
      os: [os],
      cpu: [cpu],
      ...(libc != null && { libc: [libc] }),
      license: pkg.license,
      repository: pkg.repository,
      engines: pkg.engines,
    };
    fs.writeFileSync(path.join(out, 'package.json'), JSON.stringify(manifest, null, 2) + '\n');
    fs.copyFileSync(path.join(dir, `addon-${platform}`, 'stylex_oxc.node'), path.join(out, 'stylex_oxc.node'));
    // The binary contains the Rust dependencies, so each package carries their notices.
    fs.copyFileSync(path.join(root, 'THIRD_PARTY_NOTICES.md'), path.join(out, 'THIRD_PARTY_NOTICES.md'));
    console.log(`npm/${platform}: ${manifest.name}@${manifest.version}`);
  }
  pkg.optionalDependencies = Object.fromEntries(Object.keys(PLATFORMS).map((p) => [`${pkg.name}-${p}`, pkg.version]));
  fs.writeFileSync(path.join(root, 'package.json'), JSON.stringify(pkg, null, 2) + '\n');
  console.log(`package.json: ${Object.keys(PLATFORMS).length} optionalDependencies at ${pkg.version}`);
}

module.exports = { PLATFORMS };

if (require.main === module) main();
