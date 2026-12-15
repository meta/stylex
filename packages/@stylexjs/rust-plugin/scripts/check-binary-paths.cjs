/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// Fails when the built addon embeds a build-machine path: the checkout, the target dir, the cargo
// and rustup homes, or the home directory. rustc's own `/rustc/<hash>/` paths are fine.
//   node scripts/check-binary-paths.cjs [addon]

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { buildPaths, root } = require('./cargo.cjs');

const file = path.resolve(process.argv[2] || path.join(root, 'js', 'stylex_oxc.node'));
const binary = fs.readFileSync(file);
const { repository, target, cargoHome } = buildPaths();
const prefixes = [
  repository,
  target,
  cargoHome,
  process.env.RUSTUP_HOME || path.join(os.homedir(), '.rustup'),
  process.env.GITHUB_WORKSPACE,
  os.homedir(),
].filter((p) => p != null && p.length > 3);

const found = new Set();
for (const prefix of new Set(prefixes)) {
  // On Windows a path can appear with either separator, or with escaped backslashes.
  for (const needle of new Set([prefix, prefix.split('\\').join('/'), prefix.split('\\').join('\\\\')])) {
    for (const encoding of ['utf8', 'utf16le']) {
      const bytes = Buffer.from(needle, encoding);
      for (let at = binary.indexOf(bytes); at !== -1; at = binary.indexOf(bytes, at + 1)) {
        const text = encoding === 'utf8' ? binary.toString('latin1', at, at + 200) : binary.toString('utf16le', at, at + 400);
        found.add(text.split(/[^\x20-\x7e]/)[0]);
      }
    }
  }
}

const name = path.basename(file);
if (found.size > 0) {
  console.error(`${name} embeds ${found.size} build-machine path(s):\n${[...found].sort().join('\n')}`);
  process.exit(1);
}
console.log(`${name}: no build-machine paths`);
