/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// The tools' command lines: `--name value`, `--name=value`, or `--name` alone for 'true'. Other
// arguments are positional.
function parseArgs(argv = process.argv.slice(2)) {
  const args = {};
  const pos = [];
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const eq = a.indexOf('=');
    if (!a.startsWith('--')) pos.push(a);
    else if (eq > 0) args[a.slice(2, eq)] = a.slice(eq + 1);
    else if (argv[i + 1] && !argv[i + 1].startsWith('--')) args[a.slice(2)] = argv[++i];
    else args[a.slice(2)] = 'true';
  }
  return { args, pos };
}

module.exports = { parseArgs };
