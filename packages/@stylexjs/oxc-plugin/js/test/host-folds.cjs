#!/usr/bin/env node
'use strict';
// Folds that ask Node (Math.pow on Windows, Math functions on a Node built with fused
// multiply-adds such as macOS arm64) give what Babel gives, on any OS: the pow and math
// correctness cases with OXS_FOLD_WITH_NODE=1.
//   node js/test/host-folds.cjs
const { spawnSync } = require('node:child_process');
const path = require('node:path');

const run = path.join(__dirname, '../../tests/correctness/run.cjs');
let failed = 0;
for (const group of ['> pow >', '> math >']) {
  const r = spawnSync(process.execPath, [run, '--only', group], {
    env: { ...process.env, OXS_FOLD_WITH_NODE: '1' },
    encoding: 'utf8',
  });
  const last = (r.stdout.trim().split('\n').pop() || '').trim();
  console.log(`${group.replace(/[> ]/g, '')}: ${last}`);
  if (r.status !== 0) {
    failed++;
    console.log(r.stdout + r.stderr);
  }
}
if (failed) process.exit(1);
console.log('host folds: ok');
