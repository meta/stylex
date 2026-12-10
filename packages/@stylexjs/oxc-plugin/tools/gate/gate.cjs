#!/usr/bin/env node
/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// The merge gate. Builds the addon (release), then runs cargo test and every package test step
// in parallel, and writes stable test ids.
//   node tools/gate/gate.cjs [--out DIR] [--skip-build]
//   OXS_GATE_PKG=<checkout>/packages/@stylexjs/oxc-plugin node <main>/tools/gate/gate.cjs
// OXS_PRIVATE_CORPUS=<dir> adds the private corpus step (no ids, counts only; see
// tests/private/run.cjs).
// Writes to DIR (default .gate/ in this package):
//   passing.txt   one stable id per passing test, sorted. No machine paths.
//   scoreboard.md counts per step and the gate runtime.
//   status.json   exit status of the build, cargo test and every step.
//   logs/         one log per step.
// Exit code 0 when the build, cargo test and every step pass.

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn, spawnSync } = require('node:child_process');

// OXS_GATE_PKG runs this gate against another checkout (a merge queue can run main's gate on a
// branch).
const pkg = path.resolve(process.env.OXS_GATE_PKG || path.join(__dirname, '../..'));
const repo = path.resolve(pkg, '../../..');
const argv = process.argv.slice(2);
const out = path.resolve(argv.includes('--out') ? argv[argv.indexOf('--out') + 1] : path.join(pkg, '.gate'));
const cache = path.resolve(process.env.OXS_GATE_CACHE || path.join(pkg, '.build/gate-cache'));
const cpus = os.cpus().length;
const t0 = Date.now();

fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(path.join(out, 'logs'), { recursive: true });
fs.mkdirSync(cache, { recursive: true });
const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'oxs-gate-'));

const env = {
  ...process.env,
  STYLEX_OXC_PLUGIN: '1',
  INIT_CWD: pkg,
  RUST_MIN_STACK: process.env.RUST_MIN_STACK || String(16 * 1024 * 1024),
  FORCE_COLOR: '0',
  NO_COLOR: '1',
};
// Test scripts read OXS (candidate module) and STYLEX_MAIN (reference checkout). The gate always
// tests this checkout against its own Babel plugin.
delete env.OXS;
delete env.STYLEX_MAIN;
delete env.STYLEX_REPO;

// The package's cargo environment (path remapping), so cargo test shares the build's compiled
// dependencies. Older checkouts without it run cargo with the plain environment.
const cargoScripts = path.join(pkg, 'scripts/cargo.cjs');
function cargoEnv() {
  if (!fs.existsSync(cargoScripts) || !require(cargoScripts).cargoEnv) return {};
  const e = require(cargoScripts).cargoEnv();
  return { CARGO_ENCODED_RUSTFLAGS: e.CARGO_ENCODED_RUSTFLAGS, SOURCE_DATE_EPOCH: e.SOURCE_DATE_EPOCH };
}

function hasTarget(target) {
  const r = spawnSync('rustc', ['--print', 'target-libdir', '--target', target], { encoding: 'utf8' });
  return r.status === 0 && fs.existsSync(r.stdout.trim()) && fs.readdirSync(r.stdout.trim()).some((f) => f.startsWith('libstd-'));
}

function sh(name, cmd, args, opts = {}) {
  const log = path.join(out, 'logs', `${name}.log`);
  const fd = fs.openSync(log, 'w');
  const start = Date.now();
  return new Promise((resolve) => {
    const child = spawn(cmd, args, { cwd: opts.cwd || pkg, env: { ...env, ...(opts.env || {}) }, stdio: ['ignore', fd, fd] });
    const timer = setTimeout(() => child.kill('SIGKILL'), opts.timeout || 8 * 60 * 1000);
    child.on('close', (code, signal) => {
      clearTimeout(timer);
      fs.closeSync(fd);
      resolve({ name, code: code == null ? 1 : code, signal, seconds: (Date.now() - start) / 1000, log });
    });
  });
}

const readJson = (file) => {
  try {
    return JSON.parse(fs.readFileSync(file, 'utf8'));
  } catch {
    return null;
  }
};

// Rebuild the Babel plugin's lib when its sources changed. It is the reference for most steps.
function ensureBabelPlugin() {
  const root = path.join(repo, 'packages/@stylexjs/babel-plugin');
  const crypto = require('node:crypto');
  const hash = crypto.createHash('sha256');
  const walk = (dir) => {
    for (const e of fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : 1))) {
      const p = path.join(dir, e.name);
      if (e.isDirectory()) walk(p);
      else hash.update(path.relative(root, p)).update(fs.readFileSync(p));
    }
  };
  walk(path.join(root, 'src'));
  hash.update(fs.readFileSync(path.join(root, 'package.json')));
  const key = hash.digest('hex');
  const stamp = path.join(root, 'lib/.oxs-gate-src');
  if (fs.existsSync(path.join(root, 'lib/index.js')) && fs.existsSync(stamp) && fs.readFileSync(stamp, 'utf8') === key) {
    return 0;
  }
  const yarn = spawnSync('yarn', ['workspace', '@stylexjs/babel-plugin', 'build'], {
    cwd: repo,
    env,
    stdio: ['ignore', fs.openSync(path.join(out, 'logs/babel-plugin-build.log'), 'w'), 'inherit'],
  });
  if (yarn.status === 0) fs.writeFileSync(stamp, key);
  return yarn.status == null ? 1 : yarn.status;
}

// `cargo test` output: binaries announce themselves with "Running <src> (target/.../deps/<name>-<hash>)".
function cargoIds(log) {
  const ids = [];
  let failed = 0;
  let total = 0;
  let bin = '?';
  for (const line of fs.readFileSync(log, 'utf8').split('\n')) {
    // "Running unittests src/lib.rs (target/release/<...>/flow_blank-3c1f36c62fc876cc)"
    const running = /^\s*Running (?:unittests )?(\S+) \((.*)\)\s*$/.exec(line);
    if (running) {
      const exe = running[2].split(/[\\/]/).pop().replace(/\.exe$/, '').replace(/-[0-9a-f]{16}$/, '');
      bin = `${exe} (${running[1].split('\\').join('/')})`;
      continue;
    }
    const test = /^test (.+?) \.\.\. (ok|FAILED|ignored)/.exec(line);
    if (!test) continue;
    if (test[2] === 'ignored') continue;
    total++;
    if (test[2] === 'ok') ids.push(`cargo > ${bin} > ${test[1]}`);
    else failed++;
  }
  return { ids, failed, total };
}

async function main() {
  const status = { build: null, cargoTest: null, steps: {} };
  const rows = [];
  let passing = [];

  if (!argv.includes('--skip-build')) {
    const babelBuild = ensureBabelPlugin();
    status.babelPluginBuild = babelBuild;
    const build = await sh('build', process.execPath, ['scripts/build.cjs']);
    status.build = build.code;
    rows.push(['build (release addon)', build.code === 0 ? 'ok' : 'FAIL', '', '', build.seconds]);
    if (build.code !== 0 || babelBuild !== 0) {
      return finish(status, rows, passing, 'build failed');
    }
  }

  // A private copy, so cargo test relinking target/release/flow_blank cannot race the fuzzers.
  const exe = process.platform === 'win32' ? 'flow_blank.exe' : 'flow_blank';
  const flowBlank = path.join(scratch, exe);
  fs.copyFileSync(
    path.join(process.env.CARGO_TARGET_DIR ? path.resolve(process.env.CARGO_TARGET_DIR) : path.join(pkg, 'target'), 'release', exe),
    flowBlank,
  );
  fs.chmodSync(flowBlank, 0o755);
  const j = (name) => path.join(scratch, `${name}.json`);
  const node = (name, args, opts) => sh(name, process.execPath, args, opts);
  const jobs = Math.max(2, Math.min(16, Math.floor(cpus / 4)));

  const steps = [
    {
      name: 'cargo test',
      run: () => sh('cargo-test', 'cargo', ['test', '--release', '--workspace', '--no-fail-fast'], { env: cargoEnv() }),
      ids: (r) => {
        const c = cargoIds(r.log);
        status.cargoTest = r.code;
        return { ids: c.ids, passed: c.ids.length, total: c.total };
      },
    },
    // Rust formatting and lint, as CI runs them. Clippy uses its own target dir so it does not wait
    // for cargo test's build lock.
    ...[
      ['cargo fmt', 'ops > cargo fmt --check', ['fmt', '--all', '--', '--check'], {}],
      [
        'cargo clippy',
        'ops > cargo clippy -D warnings',
        ['clippy', '--locked', '--workspace', '--all-targets', '--', '-D', 'warnings'],
        { CARGO_TARGET_DIR: path.join(process.env.CARGO_TARGET_DIR ? path.resolve(process.env.CARGO_TARGET_DIR) : path.join(pkg, 'target'), 'clippy') },
      ],
      // Windows and macOS code behind cfg() only compiles there. Checked when the target's std is
      // installed (`rustup target add`), with tools/gate/stub-cc.cjs standing in for C compilers.
      ...['x86_64-pc-windows-msvc', 'aarch64-apple-darwin'].filter(hasTarget).map((t) => {
        const u = t.replace(/-/g, '_');
        const stub = path.join(__dirname, 'stub-cc.cjs');
        return [
          `cargo clippy ${t}`,
          `ops > cargo clippy -D warnings --target ${t}`,
          ['clippy', '--locked', '--workspace', '--all-targets', '--target', t, '--', '-D', 'warnings'],
          {
            [`CC_${u}`]: stub,
            [`AR_${u}`]: stub,
            CARGO_TARGET_DIR: path.join(process.env.CARGO_TARGET_DIR ? path.resolve(process.env.CARGO_TARGET_DIR) : path.join(pkg, 'target'), 'clippy'),
          },
        ];
      }),
    ].map(([name, id, args, extra]) => ({
      name,
      run: () => sh(id.replace(/[^a-z0-9]+/gi, '-'), 'cargo', args, { env: extra }),
      ids: (r) => ({ ids: r.code === 0 ? [id] : [], passed: r.code === 0 ? 1 : 0, total: 1 }),
    })),
    // The repository's spelling check (CI's crate-ci/typos job) on this package, when `typos` is
    // installed.
    ...(spawnSync('typos', ['--version']).status === 0
      ? [['typos', 'ops > typos', ['--config', '.github/workflows/typos.toml', '--format', 'brief', 'packages/@stylexjs/oxc-plugin', '.github/workflows/oxc-plugin.yml']]]
      : []
    ).map(([name, id, args]) => ({
      name,
      run: () => sh('typos', 'typos', args, { cwd: repo }),
      ids: (r) => ({ ids: r.code === 0 ? [id] : [], passed: r.code === 0 ? 1 : 0, total: 1 }),
    })),
    {
      name: 'Babel suite parity',
      run: () =>
        node('parity', ['scripts/parity.cjs', '--json', j('parity')], {
          env: {
            STYLEX_PARITY_WORKERS: String(Math.max(2, Math.min(24, Math.floor(cpus / 4)))),
            STYLEX_PARITY_BABEL_CACHE: path.join(cache, 'parity'),
            STYLEX_TEST_OUTPUT: path.join(scratch, 'parity'),
          },
        }),
      ids: () => {
        const p = readJson(j('parity'));
        if (!p) return { ids: [], passed: 0, total: 0 };
        status.suiteParity = { bothPassed: p.bothPassed, babelPassed: p.babelPassed, tests: p.tests, differences: p.differences.length };
        return { ids: p.ok, passed: p.ok.length, total: p.tests, note: `suite parity ${p.bothPassed}/${p.babelPassed} vs Babel` };
      },
    },
    {
      name: 'golden fixtures',
      run: () => node('golden', ['tests/golden.cjs', '--json', j('golden')]),
      ids: () => {
        const g = readJson(j('golden'));
        if (!g) return { ids: [], passed: 0, total: 0 };
        return { ids: g.results.filter((r) => r.ok).map((r) => r.id), passed: g.passed, total: g.total };
      },
    },
    {
      name: 'Flow fixtures, hermes samples and StyleX Flow sources',
      run: () => node('flow', ['tests/flow/run.cjs', 'fixtures', 'stylex', 'hermes', '--json', j('flow')]),
      ids: () => {
        const f = readJson(j('flow'));
        if (!f) return { ids: [], passed: 0, total: 0 };
        const ids = Object.values(f).flatMap((c) => c.ok);
        const total = Object.values(f).reduce((n, c) => n + c.tally.runs, 0);
        return { ids, passed: ids.length, total };
      },
    },
    {
      name: 'early errors vs Babel',
      run: () => node('early', ['tests/early/run.cjs', '--json', j('early')]),
      ids: () => {
        const e = readJson(j('early'));
        if (!e) return { ids: [], passed: 0, total: 0 };
        const total = Object.values(e.tally).reduce((n, v) => n + v, 0);
        return { ids: e.ok, passed: e.ok.length, total };
      },
    },
    {
      name: 'correctness vs Babel',
      run: () => node('correctness', ['tests/correctness/run.cjs', '--json', j('correctness')]),
      ids: () => {
        const c = readJson(j('correctness'));
        if (!c) return { ids: [], passed: 0, total: 0 };
        return { ids: c.ok, passed: c.ok.length, total: c.ok.length + c.differences.length };
      },
    },
    {
      // #2008's test inputs (tests/corpus2008/corpus.json) vs the Babel plugin. Filed
      // differences (known.json) get no id; any other difference fails the step.
      name: 'corpus2008 vs Babel',
      run: () =>
        node('corpus2008', ['tests/corpus2008/run.cjs', '--json', j('corpus2008'), '--jobs', String(jobs)], {
          env: { STYLEX_CORPUS_BABEL_CACHE: path.join(cache, 'corpus2008'), OXS_VERIFY_OUTPUT: '1' },
        }),
      ids: () => {
        const c = readJson(j('corpus2008'));
        if (!c) return { ids: [], passed: 0, total: 0 };
        status.corpus2008 = { cases: c.cases, passing: c.passing, known: c.known, unexpected: c.unexpected };
        return {
          ids: c.ok,
          passed: c.ok.length,
          total: c.passing + c.known + c.unexpected,
          note: `${c.known} filed differences, ${c.unexpected} new, ${c.cases - c.passing - c.known - c.unexpected} not compared`,
        };
      },
    },
    ...[
      ['js: flow option', 'js > flow-option', ['js/test/flow-option.cjs']],
      ['js: Babel pipeline', 'js > babel-pipeline', ['js/test/babel-pipeline.cjs']],
      ['js: options parity', 'js > options-parity', ['js/test/options-parity.cjs']],
      ['js: folds with Node', 'js > host-folds', ['js/test/host-folds.cjs']],
      ['Flow StyleX fuzz', 'fuzz > flow-stylex 200 seed 1', ['tests/flow/fuzz-stylex.cjs', '200', '1']],
      ['Flow lowering fuzz', 'fuzz > flow-lower 300 seed 1', ['tests/flow/fuzz-lower.cjs', flowBlank, '300', '1']],
      ['Flow fast path fuzz', 'fuzz > flow-types 2000 seed 1', ['tests/flow/fuzz-types.cjs', flowBlank, '2000', '1']],
      ['license inventory', 'ops > license inventory is current', ['scripts/licenses.cjs', '--check']],
      ['addon paths', 'ops > addon embeds no build-machine paths', ['scripts/check-binary-paths.cjs']],
    ]
      .filter(([, , args]) => fs.existsSync(path.join(pkg, args[0])))
      .map(([name, id, args]) => ({
      name,
      run: () => node(id.replace(/[^a-z0-9]+/gi, '-'), args),
      ids: (r) => ({ ids: r.code === 0 ? [id] : [], passed: r.code === 0 ? 1 : 0, total: 1 }),
    })),
    {
      // Inputs and host situations that must give a catchable error, never a crash
      // (tests/robust). A failing probe drops its id; the step itself only fails on no results.
      name: 'robustness probes',
      run: () => node('robust', ['tests/robust/run.cjs', '--json', j('robust'), '--jobs', String(jobs), '--report-only']),
      ids: () => {
        const r = readJson(j('robust'));
        if (!r) return { ids: [], passed: 0, total: 0 };
        return { ids: r.ok, passed: r.ok.length, total: r.total, note: `${r.total - r.ok.length} failing` };
      },
    },
    {
      name: 'fuzz smoke vs the Babel plugin',
      run: () =>
        node('fuzz', [
          'tools/fuzz/run.cjs',
          '--candidate',
          'js/index.js',
          '--count',
          '1000',
          '--seed',
          'package-test-1',
          '--jobs',
          String(jobs),
          '--minimize',
          '20',
          '--out',
          path.join(scratch, 'fuzz'),
        ], { env: { OXS_VERIFY_OUTPUT: '1' } }),
      ids: (r) => {
        const s = readJson(path.join(scratch, 'fuzz/summary.json'));
        const ok = r.code === 0 && s && s.against === 0;
        status.fuzz = s ? { against: s.against } : null;
        return {
          ids: ok ? ['fuzz > package-test-1 x1000'] : [],
          passed: ok ? 1 : 0,
          total: 1,
          note: s ? `${s.against} against the candidate` : 'no summary',
        };
      },
    },
  ];

  // Opt-in (OXS_PRIVATE_CORPUS=<dir>): a local corpus that cannot be shared
  // (tests/private/run.cjs). It adds no ids, so passing.txt is the same with it on or off, and
  // reports counts only.
  if (process.env.OXS_PRIVATE_CORPUS) {
    steps.push({
      name: 'private corpus vs Babel (opt-in)',
      run: () => node('private', ['tests/private/run.cjs', '--json', j('private'), '--jobs', String(jobs)]),
      ids: () => {
        const w = readJson(j('private'));
        if (!w) return { ids: [], passed: 0, total: 0, note: 'no corpus' };
        const sets = Object.entries(w.sets);
        status.privateCorpus = { files: w.files, unexplained: w.unexplained, sets: Object.fromEntries(sets.map(([k, t]) => [k, t.same])) };
        const same = sets.reduce((n, [, t]) => n + t.same, 0);
        return {
          ids: [],
          passed: same,
          total: w.files * sets.length,
          note: `${sets.map(([k, t]) => `${k} ${t.same}/${w.files}`).join(', ')}, ${w.unexplained} unexplained`,
        };
      },
    });
  }

  const results = await Promise.all(steps.map((s) => s.run()));
  for (let i = 0; i < steps.length; i++) {
    const r = results[i];
    let got;
    try {
      got = steps[i].ids(r);
    } catch (e) {
      got = { ids: [], passed: 0, total: 0, note: `id parse failed: ${e.message}` };
    }
    status.steps[steps[i].name] = r.code;
    passing.push(...got.ids);
    rows.push([steps[i].name, r.code === 0 ? 'ok' : 'FAIL', `${got.passed}/${got.total}`, got.note || '', r.seconds]);
  }
  return finish(status, rows, passing);
}

function finish(status, rows, passing, reason) {
  passing = [...new Set(passing)].sort();
  // Ids must name tests, never the machine or the checkout.
  const leaks = passing.filter((id) => /(^|[\s"'(])\/(data|tmp|var|home|Users|private)\/|[A-Za-z]:\\|oxs-gate-|oxc-plugin-test-/.test(id));
  status.idLeaks = leaks.length;
  fs.writeFileSync(path.join(out, 'passing.txt'), passing.join('\n') + (passing.length ? '\n' : ''));
  const seconds = (Date.now() - t0) / 1000;
  status.seconds = seconds;
  status.passing = passing.length;
  const head = spawnSync('git', ['-C', repo, 'rev-parse', '--short=12', 'HEAD'], { encoding: 'utf8' }).stdout.trim();
  const ok =
    !reason &&
    leaks.length === 0 &&
    (status.build === 0 || status.build === null) &&
    Object.values(status.steps).every((c) => c === 0);
  status.ok = ok;
  const sp = status.suiteParity;
  const md = [
    `# oxs gate scoreboard`,
    ``,
    `- commit ${head}`,
    `- result **${ok ? 'pass' : 'FAIL'}**${reason ? ` (${reason})` : ''}`,
    `- gate runtime ${seconds.toFixed(0)} s on ${cpus} CPUs`,
    `- passing ids ${passing.length}`,
    sp ? `- suite parity ${sp.bothPassed}/${sp.babelPassed} vs Babel (${sp.tests} tests, ${sp.differences} differences)` : `- suite parity not measured`,
    leaks.length ? `- **${leaks.length} ids contain machine paths** (gate fails)` : null,
    ``,
    `| step | status | passed | note | seconds |`,
    `|---|---|---|---|---|`,
    ...rows.map((r) => `| ${r[0]} | ${r[1]} | ${r[2]} | ${r[3]} | ${Number(r[4]).toFixed(0)} |`),
    ``,
    `Step logs are in logs/ next to this file.`,
    ``,
  ]
    .filter((l) => l !== null)
    .join('\n');
  fs.writeFileSync(path.join(out, 'scoreboard.md'), md);
  fs.writeFileSync(path.join(out, 'status.json'), JSON.stringify(status, null, 2));
  fs.rmSync(scratch, { recursive: true, force: true });
  console.log(md);
  process.exitCode = ok ? 0 : 1;
}

main().catch((e) => {
  console.error(e);
  process.exitCode = 2;
});
