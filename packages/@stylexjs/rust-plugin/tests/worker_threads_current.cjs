/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */
'use strict';
const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const path = require('node:path');
const test = require('node:test');

// Each worker loads the addon on its own thread. The second must still run
// after the first, whose thread loaded the allocator, has exited.
test('sequential workers each compile after the first has exited', () => {
  const pkg = path.join(__dirname, '..');
  const script = `
    const { Worker } = require('node:worker_threads');
    const code = 'const r = require(' + JSON.stringify(${JSON.stringify(pkg)}) + ').transformSync(' +
      JSON.stringify("import * as z from '@stylexjs/stylex'; export const s = z.create({a: {color: 'red'}});") +
      ", {filename: '/app/a.js', runtimeInjection: false}); require('node:worker_threads').parentPort.postMessage(r.code);";
    (async () => {
      for (let i = 0; i < 3; i++) {
        const out = await new Promise((resolve, reject) => {
          const w = new Worker(code, { eval: true });
          let message = null;
          w.on('message', (m) => { message = m; });
          w.on('error', reject);
          w.on('exit', () => resolve(message));
        });
        process.stdout.write(String(out.includes('$$css')) + '\\n');
      }
    })();
  `;
  const run = spawnSync(process.execPath, ['-e', script], { encoding: 'utf8' });
  assert.equal(run.signal, null, run.stderr);
  assert.equal(run.status, 0, run.stderr);
  assert.equal(run.stdout, 'true\ntrue\ntrue\n');
});
