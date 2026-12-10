/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// One benchmark for Babel, oxs, #2008 and oj on the same files.
//
//   yarn workspace @stylexjs/oxc-plugin bench [--sets fixtures,apps,lots,private]
//     [--modes warm,cold,first,pool] [--engines babel,oxs,b,oj] [--reps 11] [--rounds 2]
//     [--first-n 20] [--pool-threads 8] [--pool-iters 40] [--out .bench/run.json] [--write]
//
// Sets: the benchmark fixtures (perf + size, without lotsOfStyles), the example-app sources as
// the apps fed the Babel plugin (record them once with tools/bench/record-apps.cjs), the 7.3 MB
// lotsOfStyles file, and a private corpus (OXS_PRIVATE_CORPUS, counts only).
// Modes:
//   warm   the same option values on every call, a fresh options object per call
//   cold   a new classNamePrefix on every call, so caches keyed by options miss
//   first  load plus the first call, each sample a fresh process
//   pool   an 8-thread worker pool over fixtures + apps, wall time
// Every call gets a unique trailing comment, so a cache of the last parse never answers it.
// Timings on shared machines are unpinned: per file, Babel runs in its own block and the native
// engines are interleaved in a fresh random order every rep, every pass is repeated (--rounds), and `oxs` also runs as a second
// candidate `oxs~` so the A/A spread shows next to the results. --write puts the summary in
// PERF.md between the bench markers.
//
// Where the other engines live:
//   STYLEX_BENCH_B    the #2008 package dir (packages/@stylexjs/rust-plugin of a worktree of
//                     upstream/feat/stylex-rust-port, built with its own target dir).
//                     Default .bench/b/packages/@stylexjs/rust-plugin. tools/bench/build-b.sh
//                     makes it.
//   STYLEX_BENCH_OJ   an oj build's entry (a module with transformSync and
//                     processStylexRules).
//   STYLEX_BENCH_OXS  the oxs entry to time (default js/index.js here). With OXS_ADDON, a
//                     baseline build can be timed by the same harness.
//   OXS_PRIVATE_CORPUS  a private corpus dir (manifest.json, babel-compiles.json, options.json).
//                     Only counts and aggregates are reported.
// An engine or set that is not there is skipped with a note.

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const PKG = path.resolve(__dirname, '../..');
const REPO = path.resolve(PKG, '../../..');

const args = {};
for (let i = 2; i < process.argv.length; i++) {
  const k = process.argv[i];
  if (!k.startsWith('--')) continue;
  const v = process.argv[i + 1];
  if (v == null || v.startsWith('--')) args[k.slice(2)] = 'true';
  else {
    args[k.slice(2)] = v;
    i++;
  }
}

const LOC = {
  b: path.resolve(process.env.STYLEX_BENCH_B || path.join(PKG, '.bench/b/packages/@stylexjs/rust-plugin')),
  oj: process.env.STYLEX_BENCH_OJ || null,
  oxs: path.resolve(process.env.STYLEX_BENCH_OXS || path.join(PKG, 'js/index.js')),
  private: process.env.OXS_PRIVATE_CORPUS || null,
  apps: path.resolve(args.apps || path.join(PKG, '.bench/apps')),
};

// ---------------------------------------------------------------- engines

const req = (m) => require(require.resolve(m, { paths: [path.join(REPO, 'packages/@stylexjs/babel-plugin'), REPO] }));

function pluginsFor(file) {
  if (/\.tsx$/.test(file)) return ['typescript', 'jsx'];
  if (/\.(ts|mts|cts)$/.test(file)) return ['typescript'];
  return [['flow', { all: true }], 'jsx'];
}

function strip(opts, extra) {
  const out = { ...opts };
  for (const k of extra) delete out[k];
  return out;
}

// Each engine: available() -> null or why not; load() -> (case, options) => result.
const ENGINES = {
  babel: {
    available: () => (fs.existsSync(path.join(REPO, 'packages/@stylexjs/babel-plugin/lib/index.js')) ? null : 'babel-plugin is not built'),
    load() {
      const babel = req('@babel/core');
      const plugin = require(path.join(REPO, 'packages/@stylexjs/babel-plugin/lib/index.js'));
      let hermes = null;
      return (c, options) => {
        const o = { filename: c.filename, babelrc: false, configFile: false, sourceType: 'unambiguous', plugins: [[plugin, options]] };
        if (c.hermes) {
          hermes ??= req('babel-plugin-syntax-hermes-parser');
          o.plugins.unshift(hermes);
        } else o.parserOpts = { plugins: c.parserPlugins || pluginsFor(c.filename) };
        return babel.transformSync(c.code, o);
      };
    },
  },
  oxs: {
    available: () => (fs.existsSync(path.join(path.dirname(LOC.oxs), 'stylex_oxc.node')) || process.env.OXS_ADDON ? null : 'run yarn build'),
    load() {
      const mod = require(LOC.oxs);
      return (c, options) => mod.transformSync(c.code, { ...options, filename: c.filename });
    },
  },
  b: {
    available: () => (fs.existsSync(path.join(LOC.b, 'native', `stylex.${process.platform}-${process.arch}.node`)) ? null : `no #2008 build at ${LOC.b} (tools/bench/build-b.sh)`),
    load() {
      const mod = require(path.join(LOC.b, 'index.js'));
      return (c, options) => mod.transformSync(c.code, { ...strip(options, ['flowParserOptions', 'flow']), filename: c.filename });
    },
  },
  oj: {
    available: () => (LOC.oj && fs.existsSync(LOC.oj) ? null : 'set STYLEX_BENCH_OJ'),
    load() {
      const mod = require(LOC.oj);
      return (c, options) => {
        const o = strip(options, ['flowParserOptions', 'flow']);
        // oj rejects this name. false is the default, so leaving it out changes nothing.
        if (!o.enableDebugClassNames) delete o.enableDebugClassNames;
        return mod.transformSync(c.code, { ...o, filename: c.filename });
      };
    },
  },
};

// ---------------------------------------------------------------- sets

const HASTE = { unstable_moduleResolution: { type: 'haste' }, classNamePrefix: 'x' };
// The private corpus's plugin options, from <dir>/options.json ({"prod": {...}}).
function privateOptions(dir) {
  try {
    return JSON.parse(fs.readFileSync(path.join(dir, 'options.json'), 'utf8')).prod ?? {};
  } catch {
    return {};
  }
}

function collect(set) {
  const cases = [];
  if (set === 'fixtures' || set === 'lots') {
    const dir = path.join(REPO, 'packages/benchmarks');
    for (const sub of ['perf/fixtures', 'size/fixtures']) {
      for (const f of fs.readdirSync(path.join(dir, sub)).sort()) {
        if (!f.endsWith('.js')) continue;
        const file = path.join(dir, sub, f);
        if ((set === 'lots') !== (f === 'lotsOfStyles.js')) continue;
        cases.push({ name: `${sub.split('/')[0]}/${f}`, filename: file, code: fs.readFileSync(file, 'utf8'), options: HASTE });
      }
    }
  } else if (set === 'apps') {
    if (!fs.existsSync(LOC.apps)) return { skip: 'no recorded app calls (node tools/bench/record-apps.cjs)' };
    const seen = new Set();
    for (const f of fs.readdirSync(LOC.apps).sort()) {
      const m = f.match(/^calls-(.*)\.jsonl$/);
      if (!m) continue;
      for (const line of fs.readFileSync(path.join(LOC.apps, f), 'utf8').split('\n')) {
        if (!line) continue;
        const r = JSON.parse(line);
        if (!/@stylexjs\/stylex/.test(r.code) || /node_modules/.test(r.filename)) continue;
        const short = r.filename.replace(/^.*\/(example-[^/]+|packages\/[^/]+(\/[^/]+)?)\//, '$1/');
        if (seen.has(short)) continue;
        seen.add(short);
        cases.push({ name: `${m[1]}:${short}`, filename: r.filename, code: r.code, options: r.options, parserPlugins: r.parserPlugins });
      }
    }
  } else if (set === 'private') {
    if (!LOC.private || !fs.existsSync(path.join(LOC.private, 'manifest.json'))) return { skip: 'no private corpus (OXS_PRIVATE_CORPUS)' };
    const options = privateOptions(LOC.private);
    const keepFile = path.join(LOC.private, 'babel-compiles.json');
    const keep = fs.existsSync(keepFile) ? new Set(JSON.parse(fs.readFileSync(keepFile, 'utf8'))) : null;
    for (const m of JSON.parse(fs.readFileSync(path.join(LOC.private, 'manifest.json'), 'utf8'))) {
      if (keep && !keep.has(m.i)) continue;
      cases.push({ name: String(m.i), filename: m.path, code: fs.readFileSync(path.join(LOC.private, m.local), 'utf8'), options, hermes: true, private: true });
    }
    if (args['private-limit']) {
      // A fixed spread over the corpus, not the first N.
      const n = Number(args['private-limit']);
      const step = cases.length / n;
      return cases.length <= n ? cases : Array.from({ length: n }, (_, i) => cases[Math.floor(i * step)]);
    }
  }
  return cases;
}

// ---------------------------------------------------------------- stats

const median = (xs) => {
  const s = [...xs].sort((x, y) => x - y);
  const n = s.length;
  if (!n) return null;
  return n % 2 ? s[(n - 1) / 2] : (s[n / 2 - 1] + s[n / 2]) / 2;
};
const geomean = (xs) => (xs.length ? Math.exp(xs.reduce((s, x) => s + Math.log(x), 0) / xs.length) : null);
const nowUs = () => Number(process.hrtime.bigint()) / 1e3;

// ---------------------------------------------------------------- warm and cold (in process)

// Seeded, so a rerun interleaves the same way.
function prng(seed) {
  let x = seed >>> 0 || 1;
  return () => {
    x ^= x << 13;
    x ^= x >>> 17;
    x ^= x << 5;
    return (x >>> 0) / 2 ** 32;
  };
}
function shuffled(xs, rand) {
  const a = [...xs];
  for (let i = a.length - 1; i > 0; i--) {
    const j = Math.floor(rand() * (i + 1));
    [a[i], a[j]] = [a[j], a[i]];
  }
  return a;
}

function timed(engines, cases, cold, reps, rounds, stagesOf) {
  const rand = prng(0x5eed);
  const impl = Object.fromEntries(engines.map((e) => [e, ENGINES[e.replace(/~$/, '')].load()]));
  let counter = 0;
  // A unique trailing comment on every call, so no engine can answer a repeat of the same text
  // from a cache of its last parse (#2008 keeps the last Flow parse per thread). A real build
  // compiles each file once.
  let serial = 0;
  const unique = (c) => ({ ...c, code: `${c.code}\n// bench ${++serial}\n` });
  const optionsFor = (c) => (cold ? { ...c.options, classNamePrefix: `c${(++counter).toString(36)}` } : c.options);
  const errors = {};
  // One untimed call per engine and file. An engine that throws on a file leaves the file out
  // of its comparison.
  for (const c of cases) {
    for (const e of engines) {
      try {
        impl[e](unique(c), optionsFor(c));
      } catch (err) {
        (errors[e] ??= {})[c.name] = String(err && err.message).split('\n')[0].slice(0, 160);
      }
    }
  }
  const out = { errors: Object.fromEntries(Object.entries(errors).map(([e, m]) => [e, Object.keys(m).length])), rounds: [] };
  if (!cases.some((c) => c.private)) out.errorExamples = Object.fromEntries(Object.entries(errors).map(([e, m]) => [e, Object.entries(m).slice(0, 3)]));
  for (let r = 0; r < rounds; r++) {
    const per = {};
    for (const c of cases) {
      const ok = engines.filter((e) => !errors[e]?.[c.name]);
      const samples = Object.fromEntries(ok.map((e) => [e, []]));
      const time = (e) => {
        const options = optionsFor(c);
        const input = unique(c);
        const t0 = nowUs();
        impl[e](input, options);
        samples[e].push(nowUs() - t0);
      };
      // Babel first, in its own block: its garbage collections would otherwise land in the
      // native engines' samples. It is 10x to 30x slower, so fewer reps hold its median.
      const natives = ok.filter((e) => e !== 'babel');
      if (ok.includes('babel')) for (let k = 0; k < Math.min(reps, 5); k++) time('babel');
      // The native engines in a fresh random order every rep.
      for (let k = 0; k < reps; k++) for (const e of shuffled(natives, rand)) time(e);
      per[c.name] = Object.fromEntries(ok.map((e) => [e, median(samples[e])]));
    }
    out.rounds.push(per);
  }
  if (stagesOf) out.stages = stagesOf(cases, optionsFor, reps);
  return out;
}

function summarize(cases, res, engines) {
  const bytes = Object.fromEntries(cases.map((c) => [c.name, Buffer.byteLength(c.code)]));
  const rounds = res.rounds.map((per) => {
    const s = {};
    for (const e of engines) {
      const files = cases.filter((c) => per[c.name][e] != null);
      const meds = files.map((c) => per[c.name][e]);
      const total = meds.reduce((a, x) => a + x, 0);
      const vs = (o) => geomean(files.filter((c) => per[c.name][o] != null).map((c) => per[c.name][o] / per[c.name][e]));
      s[e] = {
        files: files.length,
        medianUs: median(meds),
        geomeanUs: geomean(meds),
        mbPerSec: files.reduce((a, c) => a + bytes[c.name], 0) / total,
        filesPerSec: files.length / (total / 1e6),
        vsBabel: e === 'babel' || !engines.includes('babel') ? null : vs('babel'),
        // > 1 means oxs is faster than this engine, on the files both compile.
        oxsAhead: e === 'oxs' || !engines.includes('oxs') ? null : geomean(files.filter((c) => per[c.name].oxs != null).map((c) => per[c.name][e] / per[c.name].oxs)),
      };
    }
    return s;
  });
  // A/A: each engine's per-file geomean, round against round, and oxs against its own twin.
  const aa = {};
  for (const e of engines) {
    const g = rounds.map((s) => s[e].geomeanUs);
    aa[e] = Math.max(...g) / Math.min(...g);
  }
  const twin = engines.includes('oxs~') ? rounds.map((s) => s['oxs~'].oxsAhead) : null;
  return { rounds, aaRounds: aa, aaTwin: twin };
}

// ---------------------------------------------------------------- oxs stage breakdown

function stagesFor(cases, optionsFor, reps) {
  const native = require(process.env.OXS_ADDON || path.join(path.dirname(LOC.oxs), 'stylex_oxc.node'));
  if (typeof native.stageTimes !== 'function') return null;
  const mod = require(LOC.oxs);
  native.stageTimes(true);
  let total = 0;
  for (let k = 0; k < reps; k++) {
    for (const c of cases) {
      const options = { ...optionsFor(c), filename: c.filename };
      const t0 = nowUs();
      try {
        mod.transformSync(c.code, options);
      } catch {}
      total += nowUs() - t0;
    }
  }
  const s = native.stageTimes(false);
  const nativeUs = Object.values(s).reduce((a, x) => a + x, 0);
  return { totalUs: total / reps, stagesUs: Object.fromEntries(Object.entries({ ...s, 'js + napi': total - nativeUs }).map(([k, v]) => [k, v / reps])) };
}

// ---------------------------------------------------------------- first call (fresh process)

function firstChild(e) {
  const file = path.join(REPO, 'packages/benchmarks/perf/fixtures/create-complex.js');
  const c = { name: 'create-complex', filename: file, code: fs.readFileSync(file, 'utf8'), options: HASTE };
  const t0 = nowUs();
  const run = ENGINES[e].load();
  const t1 = nowUs();
  run(c, c.options);
  const t2 = nowUs();
  run(c, c.options);
  const t3 = nowUs();
  process.stdout.write(JSON.stringify({ loadMs: (t1 - t0) / 1e3, firstMs: (t2 - t1) / 1e3, secondMs: (t3 - t2) / 1e3 }));
}

function first(engines, n) {
  const samples = Object.fromEntries(engines.map((e) => [e, []]));
  for (let k = 0; k < n; k++) {
    for (let j = 0; j < engines.length; j++) {
      const e = engines[(j + k) % engines.length];
      const r = spawnSync(process.execPath, [__filename, '--child-first', e.replace(/~$/, '')], { encoding: 'utf8', env: process.env });
      if (r.status !== 0) throw new Error(`${e} first call failed: ${r.stderr.slice(-400)}`);
      samples[e].push(JSON.parse(r.stdout));
    }
  }
  const out = {};
  for (const e of engines) {
    const m = (k) => median(samples[e].map((s) => s[k]));
    out[e] = { loadMs: m('loadMs'), firstMs: m('firstMs'), totalMs: median(samples[e].map((s) => s.loadMs + s.firstMs)), secondMs: m('secondMs'), n };
  }
  return out;
}

// ---------------------------------------------------------------- worker pool

function poolChild() {
  const { parentPort, workerData } = require('node:worker_threads');
  const run = ENGINES[workerData.engine].load();
  // Load and warm before the clock starts. Files this engine throws on are left out.
  const cases = workerData.cases.filter((c) => {
    try {
      run(c, c.options);
      return true;
    } catch {
      return false;
    }
  });
  parentPort.postMessage(cases.length);
  parentPort.once('message', () => {
    for (let it = 0; it < workerData.iters; it++) {
      for (let i = 0; i < cases.length; i++) {
        const c = cases[(i * 7 + workerData.id * 13 + it) % cases.length];
        run(c, c.options);
      }
    }
    parentPort.postMessage('done');
  });
}

async function poolOnce(engine, cases, threads, iters) {
  const { Worker } = require('node:worker_threads');
  const workers = [];
  const ok = await Promise.all(Array.from({ length: threads }, (_, id) => new Promise((resolve, reject) => {
    const w = new Worker(__filename, { workerData: { engine, cases, iters, id } });
    workers.push(w);
    w.once('message', resolve);
    w.once('error', reject);
  })));
  const t0 = nowUs();
  await Promise.all(workers.map((w) => new Promise((resolve, reject) => {
    w.once('message', resolve);
    w.once('error', reject);
    w.postMessage('go');
  })));
  const wall = nowUs() - t0;
  await Promise.all(workers.map((w) => w.terminate()));
  return { wall, files: ok[0] };
}

async function pool(engines, cases, threads, iters, rounds) {
  const walls = Object.fromEntries(engines.map((e) => [e, []]));
  const files = {};
  for (let r = 0; r < rounds; r++) {
    for (let j = 0; j < engines.length; j++) {
      const e = engines[(j + r) % engines.length];
      // Babel is 30x to 100x slower: fewer iterations give it the same order of wall time.
      const p = await poolOnce(e.replace(/~$/, ''), cases, threads, e === 'babel' ? Math.min(iters, 4) : iters);
      walls[e].push(p.wall);
      files[e] = p.files;
    }
  }
  const out = {};
  for (const e of engines) {
    const w = median(walls[e]);
    const it = e === 'babel' ? Math.min(iters, 4) : iters;
    out[e] = { files: files[e], iters: it, wallMs: w / 1e3, filesPerSec: (threads * it * files[e]) / (w / 1e6), spread: Math.max(...walls[e]) / Math.min(...walls[e]) };
  }
  // Throughput ratio: an engine that leaves files out is not credited for them.
  for (const e of engines) if (out.babel && e !== 'babel') out[e].vsBabel = out[e].filesPerSec / out.babel.filesPerSec;
  return { threads, iters, files: cases.length, engines: out };
}

// ---------------------------------------------------------------- report

const f1 = (x) => (x == null ? '-' : x >= 100 ? x.toFixed(0) : x >= 10 ? x.toFixed(1) : x.toFixed(2));
const fx = (x) => (x == null ? '-' : `${x.toFixed(2)}x`);

function markdown(result) {
  const L = [];
  const meta = result.meta;
  L.push(`Run ${meta.date} on ${meta.cpus} CPUs, Node ${meta.node}, load ${meta.load.map((x) => x.toFixed(1)).join('/')}, unpinned. ` +
    `${meta.reps} reps per file, ${meta.rounds} rounds. Per-file medians. "vs Babel" is the geomean of Babel time / engine time. ` +
    `"oxs ahead" is the geomean of engine time / oxs time on files both compile (above 1: oxs is faster). ` +
    `A/A: the widest round-to-round ratio of an engine's geomean, and \`oxs~\` (oxs timed as a second candidate) against oxs.`);
  for (const [key, s] of Object.entries(result.timed)) {
    if (s.skip) {
      L.push('', `**${key}**: skipped (${s.skip}).`);
      continue;
    }
    const last = s.summary.rounds[s.summary.rounds.length - 1];
    L.push('', `**${key}** (${s.files} files, ${(s.bytes / 1e6).toFixed(2)} MB${Object.keys(s.errors).length ? `, errors ${Object.entries(s.errors).map(([e, n]) => `${e} ${n}`).join(', ')}` : ''})`, '');
    L.push('| engine | median µs | vs Babel | oxs ahead | MB/s | files/s | A/A rounds |', '|---|---:|---:|---:|---:|---:|---:|');
    for (const [e, v] of Object.entries(last)) {
      L.push(`| ${e} | ${f1(v.medianUs)} | ${fx(v.vsBabel)} | ${fx(v.oxsAhead)} | ${f1(v.mbPerSec)} | ${f1(v.filesPerSec)} | ${fx(s.summary.aaRounds[e])} |`);
    }
    if (s.summary.aaTwin) L.push('', `A/A twin (oxs~ time / oxs time) by round: ${s.summary.aaTwin.map((x) => x.toFixed(3)).join(', ')}.`);
    if (s.stages) {
      const tot = s.stages.totalUs;
      L.push('', `oxs stages per pass (${f1(tot / 1e3)} ms): ${Object.entries(s.stages.stagesUs).map(([k, v]) => `${k} ${((100 * v) / tot).toFixed(0)}%`).join(', ')}.`);
    }
  }
  if (result.first) {
    L.push('', `**first call in a fresh process** (create-complex.js, median of ${Object.values(result.first)[0].n} processes)`, '');
    L.push('| engine | load ms | first call ms | load + first ms | second call ms |', '|---|---:|---:|---:|---:|');
    for (const [e, v] of Object.entries(result.first)) L.push(`| ${e} | ${f1(v.loadMs)} | ${f1(v.firstMs)} | ${f1(v.totalMs)} | ${f1(v.secondMs)} |`);
  }
  if (result.pool) {
    const p = result.pool;
    L.push('', `**${p.threads}-worker pool** (fixtures + apps, ${p.files} files, ${p.iters} passes per worker, Babel ${Math.min(p.iters, 4)}, warm, wall time after load; files an engine throws on are left out)`, '');
    L.push('| engine | files | wall ms | files/s | vs Babel (files/s) | spread |', '|---|---:|---:|---:|---:|---:|');
    for (const [e, v] of Object.entries(p.engines)) L.push(`| ${e} | ${v.files} | ${f1(v.wallMs)} | ${f1(v.filesPerSec)} | ${fx(v.vsBabel)} | ${fx(v.spread)} |`);
  }
  return L.join('\n');
}

// ---------------------------------------------------------------- main

async function main() {
  const sets = (args.sets || 'fixtures,apps,lots,private').split(',');
  const modes = (args.modes || 'warm,cold,first,pool').split(',');
  let engines = (args.engines || 'babel,oxs,b,oj').split(',');
  const notes = [];
  engines = engines.filter((e) => {
    const why = ENGINES[e.replace(/~$/, '')].available();
    if (why) notes.push(`${e} skipped: ${why}`);
    return !why;
  });
  if (engines.includes('oxs') && !engines.includes('oxs~') && args['no-twin'] == null) engines.push('oxs~');
  const reps = Number(args.reps || 11);
  const rounds = Number(args.rounds || 2);
  const result = {
    meta: { date: new Date().toISOString().slice(0, 16).replace('T', ' ') + 'Z', node: process.version, cpus: os.cpus().length, load: os.loadavg(), reps, rounds, engines, notes },
    timed: {},
  };
  for (const n of notes) console.error(n);
  for (const set of sets) {
    const cases = collect(set);
    for (const mode of modes.filter((m) => m === 'warm' || m === 'cold')) {
      const key = `${set} ${mode}`;
      if (cases.skip) {
        result.timed[key] = { skip: cases.skip };
        continue;
      }
      // The big file and the large sample get fewer reps.
      const r = set === 'lots' ? Math.max(3, Math.ceil(reps / 2)) : set === 'private' ? Math.max(3, Math.ceil(reps / 2)) : reps;
      const t0 = Date.now();
      const res = timed(engines, cases, mode === 'cold', r, rounds, engines.includes('oxs') ? stagesFor : null);
      const summary = summarize(cases, res, engines);
      result.timed[key] = { files: cases.length, bytes: cases.reduce((a, c) => a + Buffer.byteLength(c.code), 0), errors: res.errors, errorExamples: res.errorExamples, summary, stages: res.stages };
      if (!cases.some((c) => c.private)) result.timed[key].perFile = res.rounds;
      const last = summary.rounds[summary.rounds.length - 1];
      console.error(`${key}: ${Object.entries(last).map(([e, v]) => `${e} ${f1(v.medianUs)}µs ${fx(v.vsBabel)}`).join(' | ')} (${((Date.now() - t0) / 1000).toFixed(0)} s)`);
    }
  }
  if (modes.includes('first')) {
    result.first = first(engines.filter((e) => e !== 'oxs~'), Number(args['first-n'] || 20));
    console.error(`first: ${Object.entries(result.first).map(([e, v]) => `${e} ${f1(v.totalMs)} ms`).join(' | ')}`);
  }
  if (modes.includes('pool')) {
    const cases = [...collect('fixtures'), ...(Array.isArray(collect('apps')) ? collect('apps') : [])].map(({ name, filename, code, options, parserPlugins }) => ({ name, filename, code, options, parserPlugins }));
    result.pool = await pool(engines.filter((e) => e !== 'oxs~'), cases, Number(args['pool-threads'] || 8), Number(args['pool-iters'] || 40), rounds);
    console.error(`pool: ${Object.entries(result.pool.engines).map(([e, v]) => `${e} ${f1(v.wallMs)} ms ${fx(v.vsBabel)}`).join(' | ')}`);
  }
  const md = markdown(result);
  const out = path.resolve(args.out || path.join(PKG, '.bench', `run-${Date.now()}.json`));
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.writeFileSync(out, JSON.stringify(result, null, 1));
  fs.writeFileSync(out.replace(/\.json$/, '.md'), md + '\n');
  // Synchronous, so the summary is out before worker teardown, even into a pipe.
  fs.writeSync(1, `${md}\n`);
  console.error(`wrote ${path.relative(process.cwd(), out)}`);
  if (args.write) {
    const perf = path.join(PKG, 'PERF.md');
    const text = fs.readFileSync(perf, 'utf8');
    const a = '<!-- bench:start -->';
    const b = '<!-- bench:end -->';
    if (!text.includes(a)) throw new Error('PERF.md has no bench markers');
    fs.writeFileSync(perf, `${text.slice(0, text.indexOf(a) + a.length)}\n${md}\n${text.slice(text.indexOf(b))}`);
  }
}

if (process.argv.includes('--child-first')) firstChild(args['child-first']);
else if (!require('node:worker_threads').isMainThread) poolChild();
else main().catch((e) => {
  console.error(e);
  process.exit(1);
});
