#!/usr/bin/env node
'use strict';
// js/index.js keeps V8's code cache of main.js and options.js in a per-user directory under
// the temp directory. A fresh process writes it, the next one uses it, output does not change,
// a changed source or a damaged file is not used, NODE_DISABLE_COMPILE_CACHE=1 turns it off, and
// loading inside a vm context (as Jest does) falls back to plain require.
//   node js/test/code-cache.cjs
const assert = require('node:assert');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const JS = path.join(__dirname, '..');
const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'rust-plugin-code-cache-'));
const tmp = path.join(scratch, 'tmp');
fs.mkdirSync(tmp);
const uid = typeof process.getuid === 'function' ? process.getuid() : undefined;
const cacheDir = path.join(tmp, uid === undefined ? 'stylex-rust-plugin' : `stylex-rust-plugin-${uid}`);

const CHILD = `
const oxs = require(process.argv[1]);
const code = "import * as stylex from '@stylexjs/stylex';\\nexport const s = stylex.create({ r: { color: 'red', padding: 4 } });\\n";
const out = oxs.transformSync(code, { filename: '/a/b.js', unstable_moduleResolution: { type: 'haste' } });
process.stdout.write(JSON.stringify([out.code, out.metadata.stylex]));
`;

function run(entry, env = {}, child = CHILD) {
  const r = spawnSync(process.execPath, ['-e', child, entry], {
    encoding: 'utf8',
    env: { ...process.env, NODE_DISABLE_COMPILE_CACHE: '', TMPDIR: tmp, TMP: tmp, TEMP: tmp, ...env },
  });
  assert.strictEqual(r.status, 0, r.stderr);
  return r.stdout;
}
const files = () => (fs.existsSync(cacheDir) ? fs.readdirSync(cacheDir).sort() : []);

try {
  const plain = run(path.join(JS, 'index.js'), { NODE_DISABLE_COMPILE_CACHE: '1' });
  assert.deepStrictEqual(files(), [], 'NODE_DISABLE_COMPILE_CACHE=1 writes no cache');

  // First process writes the cache. The next three that compile add what they compiled, and
  // after that a process reads it and leaves it alone.
  assert.strictEqual(run(path.join(JS, 'index.js')), plain);
  const written = files();
  assert.strictEqual(written.length, 1, `one cache file, got ${written}`);
  const file = path.join(cacheDir, written[0]);
  if (uid !== undefined) {
    assert.strictEqual(fs.statSync(cacheDir).mode & 0o777, 0o700);
    assert.strictEqual(fs.statSync(file).mode & 0o777, 0o600);
  }
  for (let i = 0; i < 3; i++) {
    fs.utimesSync(file, new Date(0), new Date(0));
    assert.strictEqual(run(path.join(JS, 'index.js')), plain);
    assert.notStrictEqual(fs.statSync(file).mtimeMs, 0, `compiling process ${i + 2} writes the cache`);
  }
  fs.utimesSync(file, new Date(0), new Date(0));
  assert.strictEqual(run(path.join(JS, 'index.js')), plain);
  assert.strictEqual(fs.statSync(file).mtimeMs, 0, 'a cache written by four compiling processes is not rewritten');
  // Another `-e` script uses the same cache.
  assert.strictEqual(run(path.join(JS, 'index.js'), {}, `${CHILD}\n// another script`), plain);
  assert.deepStrictEqual(files(), written, 'the code of -e is not part of the key');
  assert.strictEqual(fs.statSync(file).mtimeMs, 0);

  // A cache from a process that only loaded the package does not count: four compiling
  // processes still write it.
  fs.rmSync(file);
  run(path.join(JS, 'index.js'), {}, 'require(process.argv[1])');
  assert.deepStrictEqual(files(), written, 'a load-only process writes the cache');
  const loadOnly = fs.readFileSync(file);
  fs.utimesSync(file, new Date(0), new Date(0));
  run(path.join(JS, 'index.js'), {}, 'require(process.argv[1])');
  assert.strictEqual(fs.statSync(file).mtimeMs, 0, 'another load-only process leaves it');
  assert.strictEqual(run(path.join(JS, 'index.js')), plain);
  assert.ok(fs.readFileSync(file).length > loadOnly.length, 'a compiling process replaces it');
  for (let i = 0; i < 3; i++) assert.strictEqual(run(path.join(JS, 'index.js')), plain);
  fs.utimesSync(file, new Date(0), new Date(0));
  assert.strictEqual(run(path.join(JS, 'index.js')), plain);
  assert.strictEqual(fs.statSync(file).mtimeMs, 0, 'a complete cache is not rewritten');
  const bytes2 = fs.readFileSync(file);

  // A damaged file is not used and gets rewritten.
  const damaged = Buffer.from(bytes2);
  damaged[damaged.length - 1] ^= 0xff;
  fs.writeFileSync(file, damaged);
  assert.strictEqual(run(path.join(JS, 'index.js')), plain);
  assert.notDeepStrictEqual(fs.readFileSync(file), damaged, 'a damaged cache is rewritten');

  // A copy of the package with an edited source (same length) gets its own cache file.
  const copy = path.join(scratch, 'js');
  fs.mkdirSync(copy);
  for (const f of ['index.js', 'main.js', 'options.js', 'babel.js', 'resolve.js', 'binding.js', 'stylex_oxc.node']) {
    if (fs.existsSync(path.join(JS, f))) fs.copyFileSync(path.join(JS, f), path.join(copy, f));
  }
  const main = fs.readFileSync(path.join(copy, 'main.js'), 'utf8');
  // Same length as before, different text: still the same output.
  fs.writeFileSync(path.join(copy, 'main.js'), main.replace("'use strict';", '"use strict";'));
  assert.strictEqual(run(path.join(copy, 'index.js')), plain);
  assert.strictEqual(files().length, 2, 'an edited source gets its own cache file');

  // A cache directory others can read is not used.
  if (uid !== undefined) {
    fs.chmodSync(cacheDir, 0o755);
    const before = files();
    fs.rmSync(file);
    assert.strictEqual(run(path.join(JS, 'index.js')), plain);
    assert.deepStrictEqual(files(), before.filter((f) => f !== written[0]), 'no write to an open directory');
    fs.chmodSync(cacheDir, 0o700);
  }

  // Inside a vm context the loader falls back to the context's own require.
  const vmChild = `
const vm = require('node:vm');
const Module = require('node:module');
const entry = process.argv[1];
const m = new Module(entry, null);
m.filename = entry;
m.paths = Module._nodeModulePaths(require('node:path').dirname(entry));
const src = require('node:fs').readFileSync(entry, 'utf8');
const ctx = vm.createContext({ process, console, Buffer });
const fn = vm.runInContext(Module.wrap(src), ctx, { filename: entry });
const req = (id) => (id === './main.js' ? (ctx.__fallback = true, require(require('node:path').join(require('node:path').dirname(entry), id))) : require(id));
req.resolve = require.resolve;
fn.call(m.exports, m.exports, req, m, entry, require('node:path').dirname(entry));
if (!ctx.__fallback) throw new Error('no fallback in a vm context');
if (typeof m.exports.transformSync !== 'function') throw new Error('no API');
`;
  const r = spawnSync(process.execPath, ['-e', vmChild, path.join(JS, 'index.js')], {
    encoding: 'utf8',
    env: { ...process.env, NODE_DISABLE_COMPILE_CACHE: '', TMPDIR: tmp },
  });
  assert.strictEqual(r.status, 0, r.stderr);
  console.log('code cache: ok');
} finally {
  fs.rmSync(scratch, { recursive: true, force: true });
}
