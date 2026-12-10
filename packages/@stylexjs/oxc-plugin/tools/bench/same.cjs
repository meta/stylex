/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// Byte-identical output check for performance changes. Run `dump` once with the old build and
// once with the new one (separate processes: the addon loads once per process), then `compare`.
//
//   OXS_ADDON=<old .node> node tools/bench/same.cjs dump --out old.jsonl [--js <index.js>]
//   node tools/bench/same.cjs dump --out new.jsonl
//   node tools/bench/same.cjs compare old.jsonl new.jsonl
//
// Inputs: the Babel suite's own inputs (--suite <jsonl> from scripts/record-suite-inputs.cjs),
// the benchmark fixtures, the recorded example-app calls, lotsOfStyles, a private corpus when
// OXS_PRIVATE_CORPUS names one, and fuzz programs
// (--seeds a,b --count 3000, from tools/fuzz/gen.cjs). Each input runs in three option modes, in
// one fixed order so both builds see the same cache history:
//   warm   one options object for every call
//   cold   a new classNamePrefix on every call
//   alt    two prefixes, alternating
// Each record is a hash of the code, map, metadata, CSS (processStylexRules) and error message.
// Records hold hashes only, so the private corpus's output never leaves the machine.

const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');

const PKG = path.resolve(__dirname, '../..');
const REPO = path.resolve(PKG, '../../..');
const args = {};
const pos = [];
for (let i = 2; i < process.argv.length; i++) {
  const k = process.argv[i];
  if (k.startsWith('--')) args[k.slice(2)] = process.argv[++i];
  else pos.push(k);
}

const HASTE = { unstable_moduleResolution: { type: 'haste' }, classNamePrefix: 'x' };
// The private corpus's plugin options, from <dir>/options.json ({"prod": {...}}).
function privateOptions(dir) {
  try {
    return JSON.parse(fs.readFileSync(path.join(dir, 'options.json'), 'utf8')).prod ?? {};
  } catch {
    return {};
  }
}

function inputs() {
  const list = [];
  if (args.suite) {
    fs.readFileSync(path.resolve(args.suite), 'utf8').split('\n').forEach((l, i) => {
      if (!l) return;
      const r = JSON.parse(l);
      if (/"__(function|regexp|unserializable)"/.test(JSON.stringify(r.options || {}))) return;
      list.push({ id: `suite:${i}`, code: r.code, filename: r.filename, options: { ...(r.options || {}), __parserPlugins: r.parserPlugins } });
    });
  }
  const bench = path.join(REPO, 'packages/benchmarks');
  for (const sub of ['perf/fixtures', 'size/fixtures']) {
    for (const f of fs.readdirSync(path.join(bench, sub)).sort()) {
      if (!f.endsWith('.js')) continue;
      const file = path.join(bench, sub, f);
      list.push({ id: `bench:${sub}/${f}`, code: fs.readFileSync(file, 'utf8'), filename: file, options: HASTE });
    }
  }
  const apps = path.join(PKG, '.bench/apps');
  if (fs.existsSync(apps)) {
    for (const f of fs.readdirSync(apps).sort()) {
      fs.readFileSync(path.join(apps, f), 'utf8').split('\n').forEach((l, i) => {
        if (!l) return;
        const r = JSON.parse(l);
        list.push({ id: `app:${f}:${i}`, code: r.code, filename: r.filename, options: { ...r.options, __parserPlugins: r.parserPlugins } });
      });
    }
  }
  const corpus = process.env.OXS_PRIVATE_CORPUS;
  if (corpus && fs.existsSync(path.join(corpus, 'manifest.json'))) {
    const options = privateOptions(corpus);
    for (const m of JSON.parse(fs.readFileSync(path.join(corpus, 'manifest.json'), 'utf8'))) {
      list.push({ id: `private:${m.i}`, code: fs.readFileSync(path.join(corpus, m.local), 'utf8'), filename: m.path, options });
    }
  }
  if (args.seeds) {
    const { gen, render } = require(path.join(PKG, 'tools/fuzz/gen.cjs'));
    const root = path.join(PKG, 'tools/fuzz/root');
    const count = Number(args.count || 3000);
    for (const seed of args.seeds.split(',')) {
      for (let i = 0; i < count; i++) {
        const input = render(gen(seed, i), { root, compileVars: null });
        if (input == null) continue;
        list.push({ id: `fuzz:${seed}:${i}`, code: input.code, filename: input.filename, options: { ...input.options, __parserPlugins: input.parserPlugins } });
      }
    }
  }
  return list;
}

function dump() {
  const mod = require(path.resolve(args.js || path.join(PKG, 'js/index.js')));
  const list = inputs();
  const out = [];
  let n = 0;
  const hash = (x) => crypto.createHash('sha256').update(x).digest('hex').slice(0, 24);
  const fuzzRoot = path.join(PKG, 'tools/fuzz/root');
  const cwd = process.cwd();
  for (const mode of ['warm', 'cold', 'alt']) {
    for (const c of list) {
      n++;
      const options =
        mode === 'warm' ? c.options : { ...c.options, classNamePrefix: mode === 'cold' ? `p${n.toString(36)}` : n % 2 ? 'a' : 'bb' };
      let rec;
      if (c.id.startsWith('fuzz:')) process.chdir(fuzzRoot);
      try {
        const r = mod.transformSync(c.code, { ...options, filename: c.filename });
        let css;
        try {
          css = mod.processStylexRules(r.metadata.stylex, { useLayers: false });
        } catch (e) {
          css = `ERR ${e && e.message}`;
        }
        rec = JSON.stringify([r.code, r.map, r.metadata, css, r.warnings ?? null, r.errors ?? null]);
      } catch (e) {
        rec = JSON.stringify(['ERR', String(e && e.message), e && e.loc]);
      }
      if (c.id.startsWith('fuzz:')) process.chdir(cwd);
      out.push(`${mode} ${c.id} ${hash(rec)}`);
    }
  }
  fs.writeFileSync(path.resolve(args.out), out.join('\n') + '\n');
  console.log(`${list.length} inputs x 3 modes -> ${args.out}`);
}

function compare(a, b) {
  const read = (f) => new Map(fs.readFileSync(f, 'utf8').split('\n').filter(Boolean).map((l) => {
    const i = l.lastIndexOf(' ');
    return [l.slice(0, i), l.slice(i + 1)];
  }));
  const A = read(a);
  const B = read(b);
  let same = 0;
  const diff = [];
  for (const [k, v] of A) {
    if (B.get(k) === v) same++;
    else diff.push(k);
  }
  const groups = {};
  for (const k of diff) {
    const g = k.split(' ')[0] + ' ' + k.split(' ')[1].split(':')[0];
    groups[g] = (groups[g] || 0) + 1;
  }
  console.log(JSON.stringify({ records: A.size, same, different: diff.length, missing: [...B.keys()].filter((k) => !A.has(k)).length, groups, first: diff.filter((k) => !k.includes('private:')).slice(0, 10) }, null, 1));
  process.exit(diff.length || A.size !== B.size ? 1 : 0);
}

if (pos[0] === 'dump') dump();
else if (pos[0] === 'compare') compare(pos[1], pos[2]);
else {
  console.error('usage: same.cjs dump --out F [--suite J] [--seeds a,b --count N] | compare A B');
  process.exit(2);
}
