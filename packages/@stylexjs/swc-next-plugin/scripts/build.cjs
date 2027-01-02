/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const {
  cargoEnv,
  skippedByWorkspaceFanOut,
  targetDir,
} = require('../../../../tools/rust/cargo.cjs');

const root = path.resolve(__dirname, '..');
if (skippedByWorkspaceFanOut(root, 'build')) process.exit(0);

const target = 'wasm32-wasip1';
const binary = require('../package.json').main;
execFileSync(
  'cargo',
  [
    'build',
    '--locked',
    '--release',
    '--target',
    target,
    '-p',
    'stylex_swc_next',
  ],
  {
    cwd: root,
    env: cargoEnv(),
    stdio: 'inherit',
  },
);
fs.copyFileSync(
  path.join(targetDir(), target, 'release', binary),
  path.join(root, binary),
);
