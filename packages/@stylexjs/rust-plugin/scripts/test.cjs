/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// The package's test run. Build first (`yarn build`) and build the Babel plugin, which the
// comparisons use as the reference.
//   node scripts/test.cjs [--skip-cargo] [--skip-parity]
// Runs every step so one failure does not hide the others.

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { cargo, root, skippedByWorkspaceFanOut, targetDir } = require('./cargo.cjs');

if (skippedByWorkspaceFanOut('test')) process.exit(0);

const argv = process.argv.slice(2);
const addon = path.join(root, 'js', 'stylex_oxc.node');
if (!fs.existsSync(addon)) {
  console.error('js/stylex_oxc.node is missing. Run `yarn build` first.');
  process.exit(1);
}
const flowBlank = path.join(targetDir(), 'release', process.platform === 'win32' ? 'flow_blank.exe' : 'flow_blank');
const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'rust-plugin-test-'));

function node(args) {
  const result = spawnSync(process.execPath, args, { cwd: root, stdio: 'inherit' });
  return result.status == null ? 1 : result.status;
}

const steps = [];
if (!argv.includes('--skip-cargo')) {
  steps.push(['cargo test', () => cargo(['test', '--release', '--workspace', '--no-fail-fast'])]);
}
steps.push(
  // Fails when Cargo.lock changed and THIRD_PARTY_NOTICES.md was not regenerated.
  ['license inventory is current', () => node(['scripts/licenses.cjs', '--check'])],
  ['addon embeds no build-machine paths', () => node(['scripts/check-binary-paths.cjs'])],
  [
    'golden fixtures',
    () => {
      const json = path.join(scratch, 'golden.json');
      const status = node(['tests/golden.cjs', '--json', json]);
      if (status !== 0) return status;
      const { passed, total } = JSON.parse(fs.readFileSync(json, 'utf8'));
      // packages/compiler-conformance has 8 fixtures: fewer means some were not found.
      return passed === total && total >= 8 ? 0 : 1;
    },
  ],
  [
    'Flow fixtures and StyleX Flow sources',
    () => {
      const json = path.join(scratch, 'flow.json');
      const status = node(['tests/flow/run.cjs', 'fixtures', 'stylex', '--json', json]);
      if (status !== 0) return status;
      // Every run must match Babel outright (run.cjs alone accepts both-error, differs-also-plain
      // and any difference in the stylex corpus), and the corpora must be found.
      const { fixtures, stylex } = JSON.parse(fs.readFileSync(json, 'utf8'));
      const all = (t, min) => t.same === t.runs && t.runs >= min;
      return all(fixtures.tally, 21) && all(stylex.tally, 250) ? 0 : 1;
    },
  ],
  ['Flow StyleX fuzz', () => node(['tests/flow/fuzz-stylex.cjs', '200', '1'])],
  ['Flow lowering fuzz', () => node(['tests/flow/fuzz-lower.cjs', flowBlank, '300', '1'])],
  ['Flow fast path fuzz', () => node(['tests/flow/fuzz-types.cjs', flowBlank, '2000', '1'])],
  ['early errors vs Babel', () => node(['tests/early/run.cjs'])],
  ['correctness vs Babel', () => node(['tests/correctness/run.cjs'])],
  ['js: flow option', () => node(['js/test/flow-option.cjs'])],
  ['js: Babel pipeline', () => node(['js/test/babel-pipeline.cjs'])],
  ['js: Babel plugin scaling', () => node(['js/test/babel-scaling.cjs'])],
  ['js: options parity', () => node(['js/test/options-parity.cjs'])],
  ['js: code cache', () => node(['js/test/code-cache.cjs'])],
  ['js: source maps', () => node(['js/test/source-maps.cjs'])],
  ['js: host values in options', () => node(['--expose-gc', 'js/test/host-refs.cjs'])],
  ['js: kept styles objects', () => node(['js/test/kept-objects.cjs'])],
  ['js: published files and entry points', () => node(['js/test/package.cjs'])],
  ['@stylexjs/unplugin with compiler: rust', () => node(['tests/unplugin.cjs'])],
  ['@stylexjs/rollup-plugin with compiler: rust', () => node(['tests/rollup-plugin.cjs'])],
  ['@stylexjs/cli with compiler: rust', () => node(['tests/cli.cjs'])],
  ['@stylexjs/postcss-plugin and its loader with compiler: rust', () => node(['tests/postcss.cjs'])],
  [
    'fuzzer vs the Babel plugin',
    () => {
      const out = path.join(scratch, 'fuzz');
      const status = node([
        'tools/fuzz/run.cjs',
        '--candidate',
        'js/index.js',
        '--count',
        '1000',
        '--seed',
        'package-test-1',
        '--jobs',
        String(Math.max(1, Math.min(8, os.cpus().length))),
        '--out',
        out,
      ]);
      if (status !== 0) return status;
      const summary = JSON.parse(fs.readFileSync(path.join(out, 'summary.json'), 'utf8'));
      // Every program must agree with Babel. Invalid inputs and Babel crashes do not count against
      // the candidate, so they must not stand in for agreement either.
      const agree = (summary.counts.identical || 0) + (summary.counts['both-throw-same'] || 0);
      return summary.against === 0 && agree === summary.count && summary.counts.identical >= 800 ? 0 : 1;
    },
  ],
);
if (!argv.includes('--skip-parity')) {
  steps.push(['Babel plugin suite, real plugin vs js/babel.js', () => node(['scripts/parity.cjs'])]);
}

const failed = [];
for (const [name, step] of steps) {
  console.log(`\n== ${name}`);
  if (step() !== 0) {
    failed.push(name);
    console.error(`FAILED: ${name}`);
  }
}
fs.rmSync(scratch, { recursive: true, force: true });
console.log(failed.length ? `\n${failed.length} step(s) failed: ${failed.join(', ')}` : '\nall steps passed');
process.exitCode = failed.length ? 1 : 0;
