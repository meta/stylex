/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

const { buildPaths, cargoEnv, skippedByWorkspaceFanOut, targetDir } = require('../../../../tools/rust/cargo.cjs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const root = path.resolve(__dirname, '..');
function addonLib(target = process.platform) {
  if (/darwin/.test(target)) return 'libstylex_oxc.dylib';
  if (/win32|windows/.test(target)) return 'stylex_oxc.dll';
  return 'libstylex_oxc.so';
}
const ADDON_LIB = addonLib();

function cargo(args, extraEnv = {}, program = 'cargo') {
  const result = spawnSync(program, args, { cwd: root, env: cargoEnv(extraEnv), stdio: 'inherit' });
  if (result.error) throw result.error;
  return result.status == null ? 1 : result.status;
}

module.exports = { ADDON_LIB, addonLib, buildPaths, cargo, cargoEnv, root, skippedByWorkspaceFanOut: (what) => skippedByWorkspaceFanOut(root, what), targetDir };
