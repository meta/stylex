#!/usr/bin/env node
/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// The example apps through the Babel plugin and this package's Babel drop-in (js/babel.js),
// with the exact calls each app's build makes.
//
//   node tools/apps/run.cjs [--record] [--calls DIR] [--apps a,b] [--json out.json] [--no-dev]
//
// --record builds each app once with the Babel plugin wrapped by a recorder
// (tools/bench/record-apps.cjs) and keeps its calls in DIR (default .build/apps), with the
// checkout path replaced by $REPO so a recording replays in any checkout. Without --record the
// calls in DIR are replayed. Each unique call runs with the app's options and, unless --no-dev,
// once more with dev mode on (dev builds). Compared: Babel-printed code, metadata.stylex, CSS
// (two processStylexRules configs), warnings and errors. Exit code 1 on any difference.

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const PKG = path.resolve(__dirname, '../..');
const REPO = path.resolve(PKG, '../../..');
const { args } = require('../args.cjs').parseArgs();
const callsDir = path.resolve(args.calls ?? path.join(PKG, '.build/apps'));
// The apps whose production build runs here. react-router's build fails before StyleX runs.
const APPS = (args.apps ?? 'vite,vite-react,vite-rsc,webpack,esbuild,rspack,nextjs').split(',');
const jsonOut = args.json ?? null;
const withDev = args['no-dev'] == null;

if (args.record != null) {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'stylex-apps-'));
  const r = spawnSync(process.execPath, [path.join(PKG, 'tools/bench/record-apps.cjs'), '--out', tmp, '--apps', APPS.join(',')], { stdio: 'inherit' });
  fs.mkdirSync(callsDir, { recursive: true });
  for (const app of APPS) {
    const f = path.join(tmp, `calls-${app}.jsonl`);
    if (!fs.existsSync(f)) continue;
    fs.writeFileSync(path.join(callsDir, `calls-${app}.jsonl`), fs.readFileSync(f, 'utf8').split(REPO).join('$REPO'));
  }
  fs.rmSync(tmp, { recursive: true, force: true });
  if (r.status !== 0) console.log(`record: exit ${r.status} (apps that failed to build keep no calls)`);
}

const pluginRoot = path.join(REPO, 'packages/@stylexjs/babel-plugin');
const req = (m) => require(require.resolve(m, { paths: [pluginRoot] }));
const babel = req('@babel/core');
const realMod = require(path.join(pluginRoot, 'lib/index.js'));
const real = realMod.default ?? realMod;
const oxs = require(path.join(PKG, 'js/babel.js'));
const oxsProcess = require(path.join(PKG, 'js/index.js')).processStylexRules;
const CSS = [{ useLayers: false }, { useLayers: true, enableLTRRTLComments: true }];

function compile(plugin, proc, call) {
  const warnings = [];
  const saved = [console.warn, console.error, console.log];
  console.warn = console.error = console.log = (...a) => warnings.push(a.map(String).join(' ').split(REPO).join('$REPO'));
  try {
    const r = babel.transformSync(call.code, {
      babelrc: false,
      configFile: false,
      filename: call.filename,
      highlightCode: false,
      parserOpts: { plugins: call.parserPlugins },
      plugins: [[plugin, call.options]],
    });
    const metadata = JSON.parse(JSON.stringify(r.metadata?.stylex ?? []));
    const css = CSS.map((c) => {
      try {
        return proc(metadata, c);
      } catch (e) {
        return `ERROR: ${String(e && e.message).split('\n')[0]}`;
      }
    });
    return { ok: true, code: r.code, metadata: JSON.stringify(metadata).split(REPO).join('$REPO'), css, warnings };
  } catch (e) {
    return { ok: false, error: String(e && e.message).split('\n')[0].split(REPO).join('$REPO'), warnings };
  } finally {
    [console.warn, console.error, console.log] = saved;
  }
}

function firstDiff(a, b) {
  const la = String(a).split('\n');
  const lb = String(b).split('\n');
  for (let i = 0; i < Math.max(la.length, lb.length); i++) {
    if (la[i] !== lb[i]) return { line: i + 1, babel: (la[i] ?? '').slice(0, 200), oxs: (lb[i] ?? '').slice(0, 200) };
  }
  return null;
}

const revive = (s) => JSON.parse(s.split('$REPO').join(REPO));
const report = { apps: {}, runs: 0, same: 0, diffs: [] };
for (const app of APPS) {
  const f = path.join(callsDir, `calls-${app}.jsonl`);
  if (!fs.existsSync(f)) {
    report.apps[app] = { calls: 0, runs: 0, same: 0, missing: true };
    continue;
  }
  const seen = new Set();
  const calls = [];
  for (const line of fs.readFileSync(f, 'utf8').split('\n').filter(Boolean)) {
    const c = revive(line);
    const k = JSON.stringify([c.filename, c.code, c.options]);
    if (seen.has(k)) continue;
    seen.add(k);
    calls.push(c);
  }
  const a = (report.apps[app] = { calls: calls.length, runs: 0, same: 0 });
  for (const c of calls) {
    const variants = [['prod', c.options]];
    if (withDev && !c.options.dev) variants.push(['dev', { ...c.options, dev: true }]);
    for (const [v, options] of variants) {
      const call = { ...c, options };
      const x = compile(real, real.processStylexRules, call);
      const y = compile(oxs, oxsProcess, call);
      const kinds = [];
      const detail = {};
      if (x.ok && y.ok) {
        if (x.code !== y.code) (kinds.push('code-diff'), (detail.code = firstDiff(x.code, y.code)));
        if (x.metadata !== y.metadata) (kinds.push('metadata-diff'), (detail.metadata = firstDiff(x.metadata, y.metadata)));
        const k = x.css.findIndex((s, i) => s !== y.css[i]);
        if (k >= 0) (kinds.push('css-diff'), (detail.css = { config: k, ...firstDiff(x.css[k], y.css[k]) }));
        if (x.warnings.join('\n') !== y.warnings.join('\n')) (kinds.push('warning-diff'), (detail.warnings = { babel: x.warnings, oxs: y.warnings }));
      } else if (x.ok !== y.ok) {
        kinds.push(x.ok ? 'oxs-only-error' : 'babel-only-error');
        detail.error = x.ok ? y.error : x.error;
      } else if (x.error !== y.error) {
        kinds.push('both-throw-diff');
        detail.error = { babel: x.error, oxs: y.error };
      }
      a.runs++;
      report.runs++;
      if (!kinds.length) {
        a.same++;
        report.same++;
      } else {
        report.diffs.push({ app, variant: v, file: path.relative(REPO, c.filename), kinds, detail });
      }
    }
  }
}

console.log('| app | unique calls | runs | identical |\n|---|---|---|---|');
for (const [app, a] of Object.entries(report.apps)) console.log(`| ${app} | ${a.calls}${a.missing ? ' (no recording)' : ''} | ${a.runs} | ${a.same} |`);
console.log(`\napps: ${report.same}/${report.runs} identical, ${Object.values(report.apps).filter((a) => a.missing).length} apps without a recording`);
for (const d of report.diffs) console.log(`- ${d.app} ${d.variant} ${d.file}: ${d.kinds.join(', ')} ${JSON.stringify(d.detail).slice(0, 400)}`);
if (jsonOut) fs.writeFileSync(jsonOut, JSON.stringify(report, null, 1));
process.exit(report.diffs.length || Object.values(report.apps).some((a) => a.missing) ? 1 : 0);
