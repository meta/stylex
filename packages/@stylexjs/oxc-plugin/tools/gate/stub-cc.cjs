#!/usr/bin/env node
/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// A stand-in C compiler and archiver for the gate's cross-target clippy runs. Build scripts
// (mimalloc, stacker) compile C for the target. `cargo clippy` only needs their outputs to exist,
// so this writes empty ones: `-o out`, `-Foout` or `/Foout` (cl), `-out:lib` (lib.exe) and
// `ar cq lib.a ...`.

const fs = require('node:fs');

const args = process.argv.slice(2);
const touch = (file) => fs.writeFileSync(file, '');
for (let i = 0; i < args.length; i++) {
  const a = args[i];
  if (a === '-o' && i + 1 < args.length) touch(args[++i]);
  else if (/^[-/]Fo./.test(a)) touch(a.slice(3));
  else if (/^[-/]out:/i.test(a)) touch(a.slice(a.indexOf(':') + 1));
}
if (/^[a-z]+$/.test(args[0] || '') && args[0].includes('c') && args[1]) touch(args[1]);
