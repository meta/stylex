/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// Runs the Babel plugin's own Jest suite twice, once with the real plugin and once with every
// import of it mocked to js/babel.js, and compares the two runs test by test.
//   node scripts/parity.cjs [--tests substr,substr] [--json out.json]
// Exit code 1 when any test's status or normalized failure differs.
// Env: STYLEX_PARITY_WORKERS=N runs Jest with N workers instead of in band.
//      STYLEX_PARITY_BABEL_CACHE=dir reuses the Babel run while the Babel plugin, its sources,
//      tests and the packages it bundles are unchanged.
// --json writes the suite counts and `ok`, the stable ids (`parity > <file> > <test>`) of every
// test whose status and normalized failure match Babel's.

const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const { execFileSync, spawn } = require('node:child_process');
const { stripVTControlCharacters } = require('node:util');

const packageRoot = path.resolve(__dirname, '..');
const repo = path.resolve(packageRoot, '../../..');
const babelRoot = path.join(repo, 'packages/@stylexjs/babel-plugin');
const output = path.resolve(
  process.env.STYLEX_TEST_OUTPUT || path.join(packageRoot, '.build/parity'),
);
fs.mkdirSync(output, { recursive: true });

const argv = process.argv.slice(2);
const jsonOut = argv.includes('--json') ? path.resolve(argv[argv.indexOf('--json') + 1]) : null;
const workers = Number(process.env.STYLEX_PARITY_WORKERS || 0);
const only = argv.includes('--tests')
  ? argv[argv.indexOf('--tests') + 1].split(',')
  : null;

function listFiles() {
  try {
    return execFileSync('git', ['-C', repo, 'ls-files', 'packages/@stylexjs/babel-plugin'], {
      encoding: 'utf8',
    })
      .trim()
      .split('\n');
  } catch {
    const out = [];
    const walk = (dir) => {
      for (const e of fs.readdirSync(path.join(repo, dir), { withFileTypes: true })) {
        const p = path.join(dir, e.name);
        if (e.name === 'node_modules' || e.name === 'lib') continue;
        if (e.isDirectory()) walk(p);
        else out.push(p.split(path.sep).join('/'));
      }
    };
    walk('packages/@stylexjs/babel-plugin');
    return out;
  }
}

const tests = listFiles().filter(
  (file) =>
    file.includes('/__tests__/') &&
    file.endsWith('.js') &&
    !file.includes('/__fixtures__/') &&
    (!only || only.some((s) => file.includes(s))),
);
if (!tests.length) throw new Error('No Babel plugin tests found');
if (!fs.existsSync(path.join(babelRoot, 'lib/index.js'))) {
  throw new Error('Build the Babel plugin first: yarn workspace @stylexjs/babel-plugin build');
}
const config = require(path.join(babelRoot, 'jest.config.js'));

// Everything the Babel run reads: the plugin package (sources, tests, built lib), the packages
// it bundles or imports, Jest's config and the Node version.
function babelKey() {
  const hash = crypto.createHash('sha256');
  hash.update(process.version + '\n' + tests.join('\n') + '\n');
  const roots = [
    'packages/@stylexjs/babel-plugin',
    'packages/@stylexjs/shared',
    'packages/@stylexjs/stylex',
    'packages/style-value-parser',
  ];
  const walk = (rel) => {
    const abs = path.join(repo, rel);
    let entries;
    try {
      entries = fs.readdirSync(abs, { withFileTypes: true });
    } catch {
      return;
    }
    entries.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
    for (const e of entries) {
      if (e.name === 'node_modules' || e.name === '.build') continue;
      const p = `${rel}/${e.name}`;
      if (e.isDirectory()) walk(p);
      else if (e.isFile()) hash.update(`${p}\0`).update(fs.readFileSync(path.join(repo, p)));
    }
  };
  for (const r of roots) walk(r);
  return hash.digest('hex').slice(0, 32);
}

const REPO_TOKEN = '<REPO>';
// The oxc run's Jest setup lists each test file that loaded js/babel.js in place of the plugin.
const mockLog = path.join(output, 'oxc.mocked.txt');
fs.rmSync(mockLog, { force: true });

function run(engine) {
  let cached = null;
  const cacheDir = process.env.STYLEX_PARITY_BABEL_CACHE;
  if (engine === 'babel' && cacheDir && !only) {
    cached = path.join(path.resolve(cacheDir), `babel-${babelKey()}.json`);
    if (fs.existsSync(cached)) {
      // The cache holds `<REPO>` where the run had its checkout path. Put this checkout back.
      const results = path.join(output, 'babel.results.json');
      fs.writeFileSync(results, fs.readFileSync(cached, 'utf8').split(REPO_TOKEN).join(repo));
      console.log(`babel: reused ${path.basename(cached)}`);
      return Promise.resolve(results);
    }
  }
  const configFile = path.join(output, `${engine}.config.json`);
  fs.writeFileSync(
    configFile,
    JSON.stringify({
      ...config,
      rootDir: babelRoot,
      collectCoverage: false,
      coverageThreshold: undefined,
      setupFilesAfterEnv: [
        path.join(__dirname, engine === 'oxc' ? 'oxc-jest-setup.cjs' : 'unfocus-jest-setup.cjs'),
      ],
    }),
  );
  const results = path.join(output, `${engine}.results.json`);
  fs.rmSync(results, { force: true });
  const t0 = Date.now();
  const child = spawn(
    process.execPath,
    [
      path.join(repo, 'node_modules/jest/bin/jest.js'),
      '--config',
      configFile,
      ...(workers > 0 ? [`--maxWorkers=${workers}`] : ['--runInBand']),
      '--ci',
      '--silent',
      '--watchman=false',
      '--runTestsByPath',
      ...tests.map((file) => path.join(repo, file)),
      '--json',
      `--outputFile=${results}`,
    ],
    { cwd: babelRoot, env: { ...process.env, STYLEX_PARITY_MOCK_LOG: engine === 'oxc' ? mockLog : '' }, stdio: ['ignore', 'ignore', 'pipe'] },
  );
  let stderr = '';
  child.stderr.on('data', (d) => {
    stderr += d;
    if (stderr.length > 1e6) stderr = stderr.slice(-5e5);
  });
  return new Promise((resolve, reject) => {
    child.on('error', reject);
    child.on('close', () => {
      if (!fs.existsSync(results)) {
        reject(new Error(`jest wrote no results for ${engine}\n${stderr.slice(-4000)}`));
        return;
      }
      console.log(`${engine}: jest took ${((Date.now() - t0) / 1000).toFixed(1)} s`);
      if (cached) {
        fs.mkdirSync(path.dirname(cached), { recursive: true });
        fs.writeFileSync(cached + '.tmp', fs.readFileSync(results, 'utf8').split(repo).join(REPO_TOKEN));
        fs.renameSync(cached + '.tmp', cached);
      }
      resolve(results);
    });
  });
}

// Strips colors, stack frames and code frames, which differ per compiler.
function normalizeFailure(message) {
  return stripVTControlCharacters(message)
    .split(/\r?\n/)
    .filter(
      (line) =>
        !/^\s+at /.test(line) &&
        !/^\s*>?\s*\d+ \|/.test(line) &&
        !/^\s+\|/.test(line),
    )
    .join('\n')
    .trim();
}

function outcomes(file) {
  const report = JSON.parse(fs.readFileSync(file, 'utf8'));
  const map = new Map();
  for (const suite of report.testResults) {
    const name = path.relative(repo, suite.name).split(path.sep).join('/');
    if (suite.assertionResults.length === 0) {
      map.set(`${name} (suite)`, {
        status: 'failed',
        failure: normalizeFailure(suite.message || ''),
      });
    }
    const seen = new Map();
    for (const test of suite.assertionResults) {
      // Test names are not unique within a file. Number the repeats.
      const count = (seen.get(test.fullName) ?? 0) + 1;
      seen.set(test.fullName, count);
      map.set(`${name} > ${test.fullName}${count > 1 ? ` #${count}` : ''}`, {
        status: test.status,
        failure: normalizeFailure(test.failureMessages.join('\n')),
      });
    }
  }
  return map;
}

main().catch((e) => {
  console.error(e);
  process.exitCode = 2;
});

async function main() {
const [babelFile, oxcFile] = await Promise.all([run('babel'), run('oxc')]);
const babel = outcomes(babelFile);
const oxc = outcomes(oxcFile);
const differences = [];
const ok = [];
for (const key of new Set([...babel.keys(), ...oxc.keys()])) {
  const expected = babel.get(key);
  const actual = oxc.get(key);
  if (expected?.status !== actual?.status || expected?.failure !== actual?.failure) {
    differences.push({ key, expected, actual });
  } else {
    ok.push(`parity > ${key}`);
  }
}
const babelPassed = [...babel.values()].filter((o) => o.status === 'passed');
const bothPassed = [...babel].filter(
  ([key, o]) => o.status === 'passed' && oxc.get(key)?.status === 'passed',
).length;
const oxcPassed = [...oxc.values()].filter((o) => o.status === 'passed').length;
fs.writeFileSync(path.join(output, 'differences.json'), JSON.stringify(differences, null, 2));
console.log(
  `suite parity ${bothPassed}/${babelPassed.length} vs Babel ` +
    `(${babel.size} tests; oxc passes ${oxcPassed}; differences ${differences.length})`,
);
for (const { key, expected, actual } of differences.slice(0, 30)) {
  console.log(`\n${key}\n  babel: ${expected?.status}\n  oxc:   ${actual?.status}`);
  if (expected?.failure !== actual?.failure) {
    console.log(`  babel failure:\n${expected?.failure}\n  oxc failure:\n${actual?.failure}`);
  }
}
if (jsonOut) {
  fs.writeFileSync(
    jsonOut,
    JSON.stringify(
      {
        tests: babel.size,
        babelPassed: babelPassed.length,
        bothPassed,
        oxcPassed,
        differences: differences.map((d) => d.key),
        ok,
      },
      null,
      2,
    ),
  );
}
// Both runs agreeing proves nothing when they ran the same plugin, or failed the same way: every
// test the Babel plugin runs must pass on both sides, and the oxc run must have used js/babel.js.
const mocked = new Set(fs.existsSync(mockLog) ? fs.readFileSync(mockLog, 'utf8').split('\n').filter(Boolean) : []);
const babelFailed = [...babel.values()].filter((o) => o.status !== 'passed' && o.status !== 'pending').length;
const minMocked = only ? 1 : 33;
// Test files that never load the plugin (its internal utilities) pass on both sides regardless.
const viaOxc = [...oxc].filter(([key, o]) => o.status === 'passed' && mocked.has(path.join(repo, key.split(' > ')[0]))).length;
console.log(`js/babel.js stood in for the plugin in ${mocked.size} test files (${viaOxc} passing tests); Babel's own run failed ${babelFailed}`);
// Babel's own suite fails some path tests on Windows (31 of 1109 at 0.19.2). Those fail on both
// sides, and the rest must pass.
const allowedFailures = process.platform === 'win32' ? Math.floor(babel.size / 20) : 0;
const vacuous = babelFailed > allowedFailures || bothPassed !== babelPassed.length || mocked.size < minMocked || (!only && babelPassed.length < 1000);
process.exitCode = differences.length === 0 && !vacuous ? 0 : 1;
}
