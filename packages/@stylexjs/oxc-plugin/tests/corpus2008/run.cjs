#!/usr/bin/env node
/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// Runs #2008's test corpus (corpus.json, see extract.cjs) through the Babel plugin at this
// checkout and through oxs's Babel drop-in (js/babel.js), and compares Babel-printed code,
// ordered metadata, CSS (two processStylexRules configs), warnings and errors.
//   node tests/corpus2008/run.cjs [--json out.json] [--jobs N] [--cache DIR] [--case ID] [--verbose]
// Ids: `corpus2008 > <origin> > <hash>`. A case listed in known.json is a filed difference: it
// gets no id and does not fail the step. Any other difference fails it. Babel parse errors
// (inputs that are not programs under the chosen syntax) and Babel crashes (TypeError and
// friends inside the plugin) are counted, not compared.

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { fork } = require('node:child_process');
const { NOT_COMPARED } = require('../../tools/fuzz2/differ.cjs');

const pkg = path.resolve(__dirname, '../..');

if (process.argv[2] === '--worker') return worker();

const argv = process.argv.slice(2);
const arg = (k, d) => (argv.includes(k) ? argv[argv.indexOf(k) + 1] : d);
const corpusFile = path.resolve(arg('--corpus', path.join(__dirname, 'corpus.json')));
const known = JSON.parse(fs.readFileSync(path.join(__dirname, 'known.json'), 'utf8'));
const cacheDir = arg('--cache', process.env.STYLEX_CORPUS_BABEL_CACHE || null);
const jobs = Number(arg('--jobs', Math.max(2, Math.min(16, Math.floor(os.cpus().length / 8)))));
const onlyCase = arg('--case', null);
const verbose = argv.includes('--verbose');

function main() {
  let cases = JSON.parse(fs.readFileSync(corpusFile, 'utf8')).cases;
  if (onlyCase) cases = cases.filter((c) => c.id === onlyCase || c.id.startsWith(onlyCase));
  const t0 = Date.now();
  const results = new Array(cases.length);
  // Captured env callbacks can share globals (`kept = fn` in one, `kept('x')` in another), as
  // they did in #2008's own suite. They all run in one worker, in corpus order, so the result
  // does not depend on scheduling.
  const fnQueue = cases.map((c, i) => i).filter((i) => cases[i].hasFn);
  const queue = cases.map((c, i) => i).filter((i) => !cases[i].hasFn);
  let live = 0;
  const n = Math.max(1, Math.min(jobs, Math.ceil(cases.length / 50)));
  return new Promise((resolve) => {
    for (let w = 0; w < n; w++) {
      const child = fork(__filename, ['--worker'], {
        stdio: ['ignore', 'inherit', 'inherit', 'ipc'],
        env: { ...process.env, STYLEX_CORPUS_BABEL_CACHE: cacheDir || '', ...(arg('--oxs-pkg') ? { STYLEX_CORPUS_OXS_PKG: path.resolve(arg('--oxs-pkg')) } : {}) },
      });
      live++;
      const own = w === 0 ? fnQueue : null;
      const feed = () => {
        const i = own && own.length ? own.shift() : queue.length ? queue.shift() : undefined;
        if (i === undefined) return child.send({ done: true });
        child.send({ i, c: cases[i], full: !!onlyCase });
      };
      child.on('message', (m) => {
        results[m.i] = m.r;
        feed();
      });
      child.on('exit', () => {
        if (--live === 0) resolve(finish(cases, results, t0));
      });
      feed();
    }
  });
}

function idOf(c) {
  return `corpus2008 > ${c.origin} > ${c.id}`;
}

function finish(cases, results, t0) {
  const tally = {};
  const ok = [];
  const unexpected = [];
  const knownHit = [];
  for (let i = 0; i < cases.length; i++) {
    const c = cases[i];
    const r = results[i] || { primary: 'harness-error', kinds: ['harness-error'] };
    tally[r.primary] = (tally[r.primary] || 0) + 1;
    if (r.primary === 'identical' || r.primary === 'both-throw-same') {
      ok.push(idOf(c));
    } else if (NOT_COMPARED.has(r.primary)) {
      /* counted only */
    } else if (known[c.id]) {
      knownHit.push({ id: c.id, item: known[c.id], primary: r.primary });
    } else {
      unexpected.push({ id: c.id, origin: c.origin, ...r });
    }
    if (onlyCase || verbose) {
      if (r.primary !== 'identical' || onlyCase) console.log(JSON.stringify({ id: c.id, origin: c.origin, ...r }, null, onlyCase ? 2 : 0));
    }
  }
  const staleKnown = Object.keys(known).filter((id) => {
    const i = cases.findIndex((c) => c.id === id);
    return i >= 0 && results[i] && (results[i].primary === 'identical' || results[i].primary === 'both-throw-same');
  });
  const summary = {
    cases: cases.length,
    tally,
    passing: ok.length,
    known: knownHit.length,
    unexpected: unexpected.length,
    staleKnown,
    seconds: (Date.now() - t0) / 1000,
  };
  const jsonOut = arg('--json', null);
  if (jsonOut) fs.writeFileSync(jsonOut, JSON.stringify({ ...summary, ok: ok.sort(), unexpectedCases: unexpected, knownCases: knownHit }, null, 1));
  console.log(JSON.stringify(summary));
  for (const u of unexpected.slice(0, 30)) console.log(`DIFF ${u.id} ${u.primary} ${u.origin}: ${JSON.stringify(u.detail || {}).slice(0, 300)}`);
  process.exitCode = unexpected.length === 0 ? 0 : 1;
}

// ------------------------------------------------------------------------------------ worker

function worker() {
  const { createDiffer } = require('../../tools/fuzz2/differ.cjs');
  const differ = createDiffer({
    pkg,
    oxsPkg: process.env.STYLEX_CORPUS_OXS_PKG || pkg,
    cacheDir: process.env.STYLEX_CORPUS_BABEL_CACHE || '',
  });
  process.on('message', (m) => {
    if (m.done) return process.exit(0);
    let r;
    try {
      r = differ.evaluate(m.c, { full: m.full });
    } catch (e) {
      r = { primary: 'harness-error', kinds: ['harness-error'], detail: { error: String(e && e.stack).slice(0, 500) } };
    }
    process.send({ i: m.i, r });
  });
}

main().catch((e) => {
  console.error(e);
  process.exitCode = 2;
});
