/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// Records the calls the example apps make into the Babel plugin (file text, filename, plugin
// options, parser plugins), so the benchmark can replay the app sources with the options each
// app uses. Each app is built once with the real Babel plugin wrapped by a recorder. The wrapper
// replaces packages/@stylexjs/babel-plugin/lib/index.js during the build and the real file is
// put back afterwards, even on failure.
//
//   node tools/bench/record-apps.cjs [--out DIR] [--apps vite,webpack,...]
//
// Writes DIR/calls-<app>.jsonl (default .bench/apps in this package).

const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const PKG = path.resolve(__dirname, '../..');
const REPO = path.resolve(PKG, '../../..');
const args = {};
for (let i = 2; i < process.argv.length; i++) {
  const k = process.argv[i];
  if (k.startsWith('--')) args[k.slice(2)] = process.argv[++i];
}
const out = path.resolve(args.out || path.join(PKG, '.bench/apps'));
const APPS = {
  vite: ['dist'],
  'vite-react': ['dist'],
  'vite-rsc': ['dist'],
  webpack: ['dist'],
  nextjs: ['.next'],
  esbuild: ['public/dist'],
  rspack: ['dist'],
  'react-router': ['dist'],
};
const apps = args.apps ? args.apps.split(',') : Object.keys(APPS);
const lib = path.join(REPO, 'packages/@stylexjs/babel-plugin/lib');
const real = path.join(lib, 'index.real.js');
const shim = `'use strict';
const real = require('./index.real.js');
const fs = require('node:fs');
function wrapped(api, opts) {
  const inner = real(api, opts);
  const pre = inner.pre;
  return { ...inner, pre(file) {
    if (process.env.STYLEX_BENCH_RECORD) {
      fs.appendFileSync(process.env.STYLEX_BENCH_RECORD, JSON.stringify({
        filename: file.opts.filename, code: file.code, options: opts,
        parserPlugins: (file.opts.parserOpts || {}).plugins || [],
      }) + '\\n');
    }
    return pre ? pre.call(this, file) : undefined;
  } };
}
Object.assign(wrapped, real);
wrapped.withOptions = (options) => [wrapped, options];
wrapped.default = wrapped;
module.exports = wrapped;
`;

fs.mkdirSync(out, { recursive: true });
if (fs.existsSync(real)) {
  console.error(`${real} exists: a previous run did not restore the plugin. Move it back first.`);
  process.exit(1);
}
fs.copyFileSync(path.join(lib, 'index.js'), real);
let failed = 0;
try {
  fs.writeFileSync(path.join(lib, 'index.js'), shim);
  for (const app of apps) {
    const dir = path.join(REPO, 'examples', `example-${app}`);
    for (const o of APPS[app]) fs.rmSync(path.join(dir, o), { recursive: true, force: true });
    fs.rmSync(path.join(dir, 'node_modules/.cache'), { recursive: true, force: true });
    fs.rmSync(path.join(dir, 'node_modules/.vite'), { recursive: true, force: true });
    const file = path.join(out, `calls-${app}.jsonl`);
    fs.rmSync(file, { force: true });
    // Some builds rewrite tracked config (next build edits tsconfig.json). Put it back.
    const keep = ['tsconfig.json', 'next-env.d.ts']
      .map((f) => path.join(dir, f))
      .filter((f) => fs.existsSync(f))
      .map((f) => [f, fs.readFileSync(f)]);
    const t0 = Date.now();
    const r = spawnSync('yarn', ['-s', 'example:build'], {
      cwd: dir,
      encoding: 'utf8',
      timeout: 900000,
      env: { ...process.env, NEXT_TELEMETRY_DISABLED: '1', CI: '1', STYLEX_BENCH_RECORD: file },
    });
    const n = fs.existsSync(file) ? fs.readFileSync(file, 'utf8').split('\n').filter(Boolean).length : 0;
    console.log(`${app}: exit ${r.status}, ${n} calls, ${((Date.now() - t0) / 1000).toFixed(1)} s`);
    if (r.status !== 0) {
      failed++;
      console.log(`${(r.stdout || '').slice(-1500)}\n${(r.stderr || '').slice(-1500)}`);
    }
    for (const o of APPS[app]) fs.rmSync(path.join(dir, o), { recursive: true, force: true });
    for (const [f, text] of keep) fs.writeFileSync(f, text);
  }
} finally {
  fs.copyFileSync(real, path.join(lib, 'index.js'));
  fs.rmSync(real);
}
process.exit(failed ? 1 : 0);
