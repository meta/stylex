#!/usr/bin/env node
/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// A private corpus check: oxs against the Babel plugin (behind babel-plugin-syntax-hermes-parser)
// on a local directory of files that cannot be shared. The files never leave the machine they sit
// on, and this script prints counts only. Details (sample indexes, problem kinds and
// error texts) go to <dir>/details.json, next to the sample.
//
//   node tests/private/run.cjs [--dir D] [--sets prod,dev] [--jobs N] [--json out.json] [--select]
//
// D defaults to $OXS_PRIVATE_CORPUS. It holds manifest.json ([{i, path, local}], `path` is the
// filename both compilers get), the files and optionally options.json.
// --select   writes babel-compiles.json, the indexes Babel compiles with the prod options. A run
//            compares only those.
// Compares, per file and option set: errors, metadata.stylex (exact JSON), CSS
// (processStylexRules over each side's metadata) and code after tests/flow/run.cjs's normalizer.
// Babel's results are cached under D/.babel-cache, keyed by file content, options and the Babel
// plugin build. Exit code 1 when a file differs and is not listed in D/explained.json
// ({"<set>/<index>": "<reason>"}), 2 when the sample is missing.

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');
const { spawn } = require('node:child_process');

const args = process.argv.slice(2);
const opt = (k, d) => (args.includes(k) ? args[args.indexOf(k) + 1] : d);
const dir = path.resolve(opt('--dir', process.env.OXS_PRIVATE_CORPUS || '/nonexistent'));

// Plugin options come from <dir>/options.json ({"prod": {...}}), plain defaults otherwise. dev
// adds dev mode on top.
const SETS = (() => {
  let prod = {};
  try {
    prod = JSON.parse(fs.readFileSync(path.join(dir, 'options.json'), 'utf8')).prod ?? {};
  } catch {}
  return { prod, dev: { ...prod, dev: true, debug: true } };
})();

// ---- worker: compiles a list of corpus indexes and reports per-file results (no code) ----
if (args.includes('--worker')) {
  const { compareOne } = setup();
  let input = '';
  process.stdin.on('data', (d) => (input += d));
  process.stdin.on('end', () => {
    const { items, set } = JSON.parse(input);
    const out = items.map((m) => compareOne(m, set));
    process.stdout.write(JSON.stringify(out));
  });
  return;
}

function setup() {
  const ROOT = path.resolve(__dirname, '../..');
  const SM = path.resolve(ROOT, '../../..');
  const pluginRoot = path.join(SM, 'packages/@stylexjs/babel-plugin');
  const babel = require(require.resolve('@babel/core', { paths: [pluginRoot, SM] }));
  const stylexMod = require(path.join(pluginRoot, 'lib/index.js'));
  const stylexPlugin = stylexMod.default ?? stylexMod;
  const hermes = require.resolve('babel-plugin-syntax-hermes-parser', { paths: [SM] });
  const { norm } = require(path.join(ROOT, 'tests/flow/run.cjs'));
  const oxs = require(process.env.OXS || path.join(ROOT, 'js/index.js'));
  const libKey = crypto
    .createHash('sha256')
    .update(fs.readFileSync(path.join(pluginRoot, 'lib/index.js')))
    .digest('hex')
    .slice(0, 16);
  const cacheDir = path.join(dir, '.babel-cache');
  fs.mkdirSync(cacheDir, { recursive: true });
  const head = (e) =>
    String(e && e.message !== undefined ? e.message : e)
      .split('\n')[0]
      .replace(/^\/[^:]*: /, '')
      .slice(0, 200);

  function runBabel(code, filename, set) {
    const key = crypto.createHash('sha256').update(libKey).update(set).update(filename).update(code).digest('hex');
    const file = path.join(cacheDir, key.slice(0, 2), `${key}.json`);
    try {
      return JSON.parse(fs.readFileSync(file, 'utf8'));
    } catch {}
    let r;
    try {
      const b = babel.transformSync(code, {
        filename,
        babelrc: false,
        configFile: false,
        // Not 'auto': its "deoptimised the styling" note names the file.
        compact: false,
        sourceType: 'unambiguous',
        plugins: [hermes, [stylexPlugin, SETS[set]]],
      });
      const meta = b.metadata.stylex ?? [];
      let css;
      try {
        css = stylexPlugin.processStylexRules(meta, { useLayers: false });
      } catch (e) {
        css = 'ERR ' + head(e);
      }
      let n;
      try {
        n = norm(b.code);
      } catch (e) {
        n = 'NORMFAIL ' + head(e);
      }
      r = { meta: JSON.stringify(meta), css, norm: n };
    } catch (e) {
      r = { error: head(e) };
    }
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, JSON.stringify(r));
    return r;
  }

  function compareOne(m, set) {
    const code = fs.readFileSync(path.join(dir, m.local), 'utf8');
    const b = runBabel(code, m.path, set);
    let o, oErr;
    try {
      o = oxs.transformSync(code, { ...SETS[set], filename: m.path });
    } catch (e) {
      oErr = head(e);
    }
    if (b.error && oErr) return { i: m.i, status: 'bothError' };
    if (b.error) return { i: m.i, status: 'babelErrorOnly', error: b.error };
    if (oErr) return { i: m.i, status: 'oxsErrorOnly', error: oErr };
    const problems = [];
    const oMeta = o.metadata?.stylex ?? [];
    if (JSON.stringify(oMeta) !== b.meta) problems.push('metadata');
    let oCss;
    try {
      oCss = oxs.processStylexRules(oMeta, { useLayers: false });
    } catch (e) {
      oCss = 'ERR ' + head(e);
    }
    if (oCss !== b.css) problems.push('css');
    let oNorm;
    try {
      oNorm = norm(o.code);
    } catch (e) {
      oNorm = 'NORMFAIL ' + head(e);
    }
    if (oNorm !== b.norm) problems.push('code');
    return problems.length ? { i: m.i, status: 'differs', problems } : { i: m.i, status: 'same' };
  }

  return { compareOne, runBabel, head };
}

function runPool(items, set, jobs) {
  const chunks = Array.from({ length: jobs }, () => []);
  items.forEach((m, k) => chunks[k % jobs].push(m));
  return Promise.all(
    chunks
      .filter((c) => c.length)
      .map(
        (c) =>
          new Promise((resolve, reject) => {
            // Worker stderr can name corpus files: it goes to a log next to the corpus.
            const log = fs.openSync(path.join(dir, 'worker-stderr.log'), 'a');
            const child = spawn(process.execPath, [__filename, '--worker', '--dir', dir], {
              stdio: ['pipe', 'pipe', log],
            });
            let out = '';
            child.stdout.on('data', (d) => (out += d));
            child.on('close', (code) => {
              fs.closeSync(log);
              if (code !== 0) return reject(new Error(`worker exited ${code}`));
              resolve(JSON.parse(out));
            });
            child.stdin.end(JSON.stringify({ items: c, set }));
          }),
      ),
  ).then((r) => r.flat().sort((a, b) => a.i - b.i));
}

async function main() {
  const manifestFile = path.join(dir, 'manifest.json');
  if (!fs.existsSync(manifestFile)) {
    console.error('private corpus: no manifest.json in the corpus dir (set OXS_PRIVATE_CORPUS)');
    process.exit(2);
  }
  const manifest = JSON.parse(fs.readFileSync(manifestFile, 'utf8'));
  const jobs = Number(opt('--jobs', Math.max(2, Math.min(16, Math.floor(os.cpus().length / 4)))));
  if (args.includes('--select')) {
    // Babel's own notes can name corpus files.
    console.warn = console.error = () => {};
    const { runBabel } = setup();
    const keep = [];
    for (const m of manifest) {
      const r = runBabel(fs.readFileSync(path.join(dir, m.local), 'utf8'), m.path, 'prod');
      if (!r.error) keep.push(m.i);
    }
    fs.writeFileSync(path.join(dir, 'babel-compiles.json'), JSON.stringify(keep));
    console.log(JSON.stringify({ sampled: manifest.length, babelCompiles: keep.length, babelFails: manifest.length - keep.length }));
    return;
  }
  const keep = new Set(JSON.parse(fs.readFileSync(path.join(dir, 'babel-compiles.json'), 'utf8')));
  const files = manifest.filter((m) => keep.has(m.i));
  const explained = (() => {
    try {
      return JSON.parse(fs.readFileSync(path.join(dir, 'explained.json'), 'utf8'));
    } catch {
      return {};
    }
  })();
  const sets = opt('--sets', 'prod,dev').split(',');
  const report = { sampled: manifest.length, files: files.length, sets: {} };
  const details = {};
  let unexplained = 0;
  for (const set of sets) {
    const t0 = Date.now();
    const results = await runPool(files, set, jobs);
    const tally = { same: 0, differs: 0, oxsErrorOnly: 0, babelErrorOnly: 0, bothError: 0, explained: 0, problems: {} };
    for (const r of results) {
      tally[r.status]++;
      for (const p of r.problems || []) tally.problems[p] = (tally.problems[p] || 0) + 1;
      if (r.status === 'differs' || r.status === 'oxsErrorOnly' || r.status === 'babelErrorOnly') {
        (details[set] ??= []).push(r);
        if (explained[`${set}/${r.i}`]) tally.explained++;
        else unexplained++;
      }
    }
    tally.seconds = Math.round((Date.now() - t0) / 100) / 10;
    report.sets[set] = tally;
    console.log(
      `private ${set}: ${tally.same}/${files.length} identical, ${tally.differs} differ ${JSON.stringify(tally.problems)}, ` +
        `${tally.oxsErrorOnly} oxs errors, ${tally.babelErrorOnly} Babel errors, ${tally.explained} explained (${tally.seconds} s)`,
    );
  }
  report.unexplained = unexplained;
  // Private: indexes and error texts (which can quote corpus code) stay next to the corpus.
  fs.writeFileSync(path.join(dir, 'details.json'), JSON.stringify(details, null, 1));
  const jsonOut = opt('--json', null);
  if (jsonOut) fs.writeFileSync(jsonOut, JSON.stringify(report, null, 2));
  process.exit(unexplained ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(3);
});
