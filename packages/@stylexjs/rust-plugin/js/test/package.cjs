#!/usr/bin/env node
'use strict';
// The package as npm publishes it: the files it ships, its entry points from CommonJS and ESM,
// and how js/binding.js finds the addon.
//   node js/test/package.cjs     (after `yarn build`)
const assert = require('node:assert');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const root = path.resolve(__dirname, '../..');

function run(command, args, options = {}) {
  // npm is a .cmd script on Windows and needs a shell. Node does not, and a shell would cut its
  // multi-line -e scripts at the first newline.
  const shell = process.platform === 'win32' && command === 'npm';
  const result = spawnSync(command, args, { cwd: root, encoding: 'utf8', shell, ...options });
  return { status: result.status, stdout: result.stdout, out: `${result.stdout}${result.stderr}` };
}

// The published files: the JS runtime and the notices, no tests, crates, tools or addon (the
// platform packages carry it).
const pack = run('npm', ['pack', '--dry-run', '--json', '--ignore-scripts']);
assert.strictEqual(pack.status, 0, pack.out);
// npm can print warnings (unknown env config in CI) around the JSON, so read stdout only.
const files = JSON.parse(pack.stdout.slice(pack.stdout.indexOf('['), pack.stdout.lastIndexOf(']') + 1))[0]
  .files.map((f) => f.path)
  .sort();
assert.deepStrictEqual(files, [
  'LICENSE_PROVENANCE.json',
  'README.md',
  'THIRD_PARTY_NOTICES.md',
  'js/babel.js',
  'js/binding.js',
  'js/index.js',
  'js/main.js',
  'js/options.js',
  'js/resolve.js',
  'package.json',
]);

// Every subpath the docs and the other packages use resolves through `exports`.
for (const subpath of ['', '/babel', '/package.json']) {
  require.resolve(`@stylexjs/rust-plugin${subpath}`);
}

// ESM gets the API as named exports, and the Babel plugin as the default export.
const esm = run(process.execPath, [
  '--input-type=module',
  '-e',
  `import { transformSync, createCompiler, processStylexRules } from '@stylexjs/rust-plugin';
   import plugin from '@stylexjs/rust-plugin/babel';
   console.log([transformSync, createCompiler, processStylexRules, plugin].map((f) => typeof f).join());`,
]);
assert.strictEqual(esm.out.trim(), 'function,function,function,function', esm.out);

// Without a platform package or a source build, the error names the package to install.
const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'rust-plugin-package-'));
try {
  fs.copyFileSync(path.join(root, 'js', 'binding.js'), path.join(scratch, 'binding.js'));
  const binding = JSON.stringify(path.join(scratch, 'binding.js'));
  const missing = run(process.execPath, ['-e', `require(${binding})`], { env: { ...process.env, OXS_ADDON: '' } });
  assert.notStrictEqual(missing.status, 0);
  assert.match(missing.out, /@stylexjs\/rust-plugin: (the native addon for \S+ is missing\. Install @stylexjs\/rust-plugin-\S+,|there is no prebuilt native addon)/);
  // OXS_ADDON is a path from the working directory.
  const override = run(process.execPath, ['-e', `console.log(typeof require(${binding}).Compiler)`], {
    env: { ...process.env, OXS_ADDON: path.join('js', 'stylex_oxc.node') },
  });
  assert.strictEqual(override.out.trim(), 'function', override.out);
} finally {
  fs.rmSync(scratch, { recursive: true, force: true });
}

console.log('package: files, entry points and addon loading ok');
