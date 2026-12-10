#!/usr/bin/env node
/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// Writes the code samples of hermes-parser's runtime-syntax tests (facebook/flow,
// packages/flow-parser/__tests__, MIT) to tests/flow/hermes/upstream, one file per sample, with a
// `@flow` pragma and a StyleX import so oxs parses them (a file that names no StyleX source is
// returned unparsed). `tests/flow/run.cjs hermes` compares them with Babel + hermes-parser.
//   node tests/flow/hermes/extract.cjs <facebook/flow git dir> [<rev>=HEAD]

const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');

const [git, rev = 'HEAD'] = process.argv.slice(2);
const FILES = [
  'ComponentDeclaration',
  'ComponentTypeAnnotation',
  'DeclareComponent',
  'DeclareHook',
  'Enum',
  'HookDeclaration',
  'MatchExpression',
  'MatchStatement',
  'RecordDeclaration',
  'RecordExpression',
  'TypeOperator',
];
const out = path.join(__dirname, 'upstream');
fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(out, { recursive: true });
const commit = execFileSync('git', ['-C', git, 'rev-parse', '--short=10', rev], { encoding: 'utf8' }).trim();
let n = 0;
for (const f of FILES) {
  const src = execFileSync('git', ['-C', git, 'show', `${rev}:packages/flow-parser/__tests__/${f}-test.js`], {
    encoding: 'utf8',
  });
  const re = /\bcode\s*=\s*`((?:[^`\\]|\\.)*)`/g;
  let m;
  let k = 0;
  while ((m = re.exec(src))) {
    if (m[1].includes('${')) continue;
    const lines = m[1].replace(/\\`/g, '`').replace(/\\\\/g, '\\').split('\n');
    const indent = Math.min(...lines.filter((l) => l.trim()).map((l) => l.match(/^ */)[0].length));
    const code = lines.map((l) => l.slice(indent)).join('\n').trim();
    const header = `// @flow\n// facebook/flow ${commit} packages/flow-parser/__tests__/${f}-test.js\nimport * as stylex from '@stylexjs/stylex';\n`;
    fs.writeFileSync(path.join(out, `${f}-${String(++k).padStart(2, '0')}.js`), `${header}${code}\n`);
    n++;
  }
}
console.log(`wrote ${n} samples from facebook/flow ${commit}`);
