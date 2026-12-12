/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// @stylexjs/cli with `compiler: 'rust'`: the direct path, the Babel plugin path when the CLI's
// Babel presets or plugins or a project babel.config apply, processStylexRules and the option
// check. CSS and class names must match `compiler: 'babel'`.
// Needs the CLI's lib (`npm run build --workspace=@stylexjs/cli`).
//   node tests/cli.cjs

const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { stripVTControlCharacters } = require('node:util');
const babel = require('@babel/core');

const { compileDirectory } = require('../../cli/lib/transform.js');
// The same module the CLI loads from this package.
const rust = require('../js/index.js');

function spy(name) {
  const original = rust[name];
  const calls = { count: 0 };
  rust[name] = (...args) => {
    calls.count++;
    return original(...args);
  };
  calls.restore = () => {
    rust[name] = original;
  };
  return calls;
}

// Compiles `files` ({ name: source }) in a fresh directory: the CSS bundle, the compiled files
// and the class names in them.
async function compile(compiler, files, extra = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'stylex-cli-'));
  const input = path.join(root, 'source');
  const output = path.join(root, 'src');
  fs.mkdirSync(input);
  for (const [name, code] of Object.entries(files)) fs.writeFileSync(path.join(input, name), code);
  const log = console.log;
  console.log = () => {};
  try {
    await compileDirectory({
      input,
      output,
      styleXBundleName: 'stylex_bundle.css',
      watch: false,
      babelPresets: [],
      babelPluginsPre: [],
      babelPluginsPost: [],
      modules_EXPERIMENTAL: [],
      styleXConfig: {},
      compiler,
      cachePath: path.join(root, 'cache'),
      state: {
        compiledCSSDir: null,
        compiledNodeModuleDir: null,
        styleXRules: new Map(),
        compiledJS: new Map(),
        copiedNodeModules: false,
      },
      ...extra,
    });
    const js = {};
    for (const name of Object.keys(files)) {
      js[name] = fs.readFileSync(path.join(output, name.replace(/\.\w+$/, '.js')), 'utf8');
    }
    const css = fs.readFileSync(path.join(output, 'stylex_bundle.css'), 'utf8');
    const classNames = [...new Set(Object.values(js).join('\n').match(/\bx[0-9a-z]{5,9}\b/g))].sort();
    return { css, js, classNames };
  } finally {
    console.log = log;
    fs.rmSync(root, { recursive: true, force: true });
  }
}

const basic = `
import * as stylex from '@stylexjs/stylex';
export const styles = stylex.create({
  root: { color: 'red', paddingInline: 4 },
  hover: {
    color: { default: null, ':hover': 'blue' },
    width: { default: 100, '@media (min-width: 800px)': 200 },
  },
});
`;

const tokens = `
import * as stylex from '@stylexjs/stylex';
export const colors = stylex.defineVars({ primary: 'black', accent: 'hotpink' });
export const theme = stylex.createTheme(colors, { primary: 'white', accent: 'teal' });
`;

const typed = `
import * as stylex from '@stylexjs/stylex';
type Size = number;
const size: Size = 4;
export const styles = stylex.create({ root: { padding: size, color: 'red' } });
export function Box<T>(props: { value: T }) {
  return <div {...stylex.props(styles.root)} />;
}
`;

const files = { 'basic.js': basic, 'tokens.stylex.js': tokens };

// Recolors before StyleX compiles (StyleX runs on Program entry), so the edit shows in the CSS.
const recolor = () => ({
  visitor: {
    Program(program) {
      program.traverse({
        StringLiteral(p) {
          if (p.node.value === 'red') p.node.value = 'green';
        },
      });
    },
  },
});

test("direct path matches compiler: 'babel'", async () => {
  const expected = await compile('babel', files);
  const direct = spy('transformSync');
  let actual;
  try {
    actual = await compile('rust', files);
  } finally {
    direct.restore();
  }
  assert.equal(direct.count, 2, 'compiled with transformSync');
  assert.ok(expected.css.length > 0);
  assert.equal(actual.css, expected.css);
  assert.deepEqual(actual.classNames, expected.classNames);
  for (const code of Object.values(actual.js)) {
    assert.ok(!code.includes('stylex.create('));
    assert.ok(code.includes('\nimport "./stylex_bundle.css";'), 'imports the CSS bundle');
  }
});

test('TSX compiles with presets on the Babel plugin path', async () => {
  const presets = [[require.resolve('@babel/preset-typescript'), { allExtensions: true, isTSX: true }]];
  const expected = await compile('babel', { 'Box.tsx': typed }, { babelPresets: presets });
  const direct = spy('transformSync');
  const before = rust.transformCount();
  try {
    const actual = await compile('rust', { 'Box.tsx': typed }, { babelPresets: presets });
    assert.equal(direct.count, 0, 'not the direct path');
    assert.equal(rust.transformCount(), before + 1, 'compiled by @stylexjs/rust-plugin/babel');
    assert.equal(actual.css, expected.css);
    assert.deepEqual(actual.js, expected.js);
  } finally {
    direct.restore();
  }
});

// The output is written as .js, so TypeScript, Flow and JSX that no preset removes must fail as on
// the Babel path, not reach the output.
test('without presets, syntax Babel cannot parse fails as on the Babel path', async () => {
  for (const [name, code, message] of [
    // Reported at the source position, which the compiled styles above it move.
    ['answer.ts', `${basic}export const answer: number = 42;\n`, /answer\.ts: Missing initializer in const declaration\. \(10:19\)/],
    ['Box.tsx', typed, /Box\.tsx: Missing semicolon\. \(3:4\)/],
    ['flow.js', '// @flow\ntype Size = number;\n', /flow\.js: Missing semicolon\. \(2:4\)/],
    ['view.js', 'export const view = <div />;\n', /view\.js: Support for the experimental syntax 'jsx'/],
  ]) {
    await assert.rejects(compile('babel', { [name]: code }), message);
    await assert.rejects(compile('rust', { [name]: code }), message);
  }
  // A .ts file without type syntax still compiles on the direct path.
  const expected = await compile('babel', { 'basic.ts': basic });
  const direct = spy('transformSync');
  try {
    const actual = await compile('rust', { 'basic.ts': basic });
    assert.equal(direct.count, 1, 'the direct path');
    assert.equal(actual.css, expected.css);
    assert.deepEqual(actual.classNames, expected.classNames);
  } finally {
    direct.restore();
  }
});

// The module requests in order, with the statements between them. The CSS bundle import must go
// where the Babel path's createImportPlugin puts it, since import order sets stylesheet order.
function moduleOrder(code) {
  return babel
    .parseSync(code, { babelrc: false, configFile: false, sourceType: 'module' })
    .program.body.map((node) => (node.source != null ? `${node.type} ${node.source.value}` : node.type));
}

test('the CSS bundle import goes where the Babel path puts it', async () => {
  const cases = {
    'reexport.js': "export * from './basic.js';\n",
    'reexports.js': "import './basic.js';\nexport { styles } from './basic.js';\nexport * from './tokens.stylex.js';\n",
    'noImports.js': "'use strict';\nexport const x = 1;\n",
    'empty.js': '// nothing here',
    'importAfter.js': "export const x = 1;\nimport './basic.js';\nconsole.log(x);\nexport * from './tokens.stylex.js';\n",
    ...files,
  };
  const expected = await compile('babel', cases);
  const direct = spy('transformSync');
  let actual;
  try {
    actual = await compile('rust', cases);
  } finally {
    direct.restore();
  }
  assert.equal(direct.count, Object.keys(cases).length, 'the direct path');
  assert.equal(actual.css, expected.css);
  for (const name of Object.keys(cases)) {
    assert.deepEqual(moduleOrder(actual.js[name]), moduleOrder(expected.js[name]), name);
    assert.ok(moduleOrder(actual.js[name]).includes('ImportDeclaration ./stylex_bundle.css'), name);
  }
});

test("the Babel plugin path runs with the CLI's Babel plugins", async () => {
  const noop = () => ({ visitor: {} });
  for (const extra of [
    { babelPluginsPre: [recolor] },
    { babelPluginsPost: [noop] },
    { modules_EXPERIMENTAL: ['some-package'] },
  ]) {
    const expected = await compile('babel', files, extra);
    const direct = spy('transformSync');
    const before = rust.transformCount();
    let actual;
    try {
      actual = await compile('rust', files, extra);
    } finally {
      direct.restore();
    }
    assert.equal(direct.count, 0, 'not the direct path');
    assert.equal(rust.transformCount(), before + 2, 'compiled by @stylexjs/rust-plugin/babel');
    assert.equal(actual.css, expected.css);
    assert.deepEqual(actual.js, expected.js);
  }
  assert.match((await compile('rust', files, { babelPluginsPre: [recolor] })).css, /color:green/);
});

test('the Babel plugin path runs when a project babel.config applies', async () => {
  const project = fs.mkdtempSync(path.join(os.tmpdir(), 'stylex-cli-project-'));
  const previous = process.cwd();
  try {
    fs.writeFileSync(path.join(project, 'package.json'), '{"private":true}');
    fs.mkdirSync(path.join(project, 'node_modules/@stylexjs'), { recursive: true });
    fs.symlinkSync(path.resolve(__dirname, '..'), path.join(project, 'node_modules/@stylexjs/rust-plugin'), 'junction');
    fs.writeFileSync(
      path.join(project, 'babel.config.js'),
      `module.exports = { plugins: [({ types: t }) => ({ visitor: { Program: {
        exit(p) { p.pushContainer('body', t.expressionStatement(t.stringLiteral('project config'))); },
      } } })] };`,
    );
    process.chdir(project);
    const expected = await compile('babel', { 'basic.js': basic });
    const direct = spy('transformSync');
    let actual;
    try {
      actual = await compile('rust', { 'basic.js': basic });
    } finally {
      direct.restore();
    }
    assert.equal(direct.count, 0, 'not the direct path');
    assert.ok(expected.js['basic.js'].includes('"project config"'));
    assert.ok(actual.js['basic.js'].includes('"project config"'));
    assert.equal(actual.css, expected.css);
  } finally {
    process.chdir(previous);
    fs.rmSync(project, { recursive: true, force: true });
  }
});

test("collected rules go through the Rust compiler's processStylexRules", async () => {
  const processRules = spy('processStylexRules');
  try {
    const expected = await compile('babel', files);
    assert.equal(processRules.count, 0);
    const actual = await compile('rust', files);
    assert.equal(processRules.count, 1);
    assert.equal(actual.css, expected.css);
  } finally {
    processRules.restore();
  }
});

test('a StyleX error is reported as the Babel path reports it, with a code frame', async () => {
  const code = "import * as stylex from '@stylexjs/stylex';\nexport const styles = stylex.create({ root: { color: someVar } });\n";
  const error = (compiler) =>
    compile(compiler, { 'bad.js': code }).then(
      () => assert.fail(`compiler: '${compiler}' accepted the file`),
      (e) => e,
    );
  const expected = await error('babel');
  const actual = await error('rust');
  // Code frames are colored when the terminal supports it.
  assert.match(stripVTControlCharacters(expected.message), /bad\.js: Referenced constant is not defined\.\n.*\n> 2 \|/);
  // The paths differ only in the temporary directory.
  const strip = (message) => message.replace(/^.*bad\.js: /, '');
  assert.equal(strip(actual.message), strip(expected.message));
  assert.equal(actual.code, expected.code);
});

test('the project babel.config is looked up once per working directory', async () => {
  const project = fs.mkdtempSync(path.join(os.tmpdir(), 'stylex-cli-project-'));
  const previous = process.cwd();
  try {
    fs.writeFileSync(path.join(project, 'package.json'), '{"private":true}');
    fs.mkdirSync(path.join(project, 'node_modules/@stylexjs'), { recursive: true });
    fs.symlinkSync(path.resolve(__dirname, '..'), path.join(project, 'node_modules/@stylexjs/rust-plugin'), 'junction');
    process.chdir(project);
    const direct = spy('transformSync');
    try {
      await compile('rust', { 'a.js': basic });
      // Babel would see this config from now on. The CLI keeps its first answer.
      fs.writeFileSync(path.join(project, 'babel.config.js'), 'module.exports = {};');
      await compile('rust', { 'b.js': basic });
      assert.equal(direct.count, 2, 'both files took the direct path');
    } finally {
      direct.restore();
    }
  } finally {
    process.chdir(previous);
    fs.rmSync(project, { recursive: true, force: true });
  }
});

test('an invalid compiler value throws a TypeError', async () => {
  for (const value of ['swc', null, 1]) {
    await assert.rejects(compile(value, files), {
      name: 'TypeError',
      message: /compiler must be 'babel' or 'rust'/,
    });
  }
});

test("compiler: 'rust' without @stylexjs/rust-plugin installed fails clearly", async () => {
  const project = fs.mkdtempSync(path.join(os.tmpdir(), 'stylex-cli-project-'));
  const previous = process.cwd();
  try {
    fs.writeFileSync(path.join(project, 'package.json'), '{"private":true}');
    process.chdir(project);
    await assert.rejects(compile('rust', files), /compiler: 'rust' needs @stylexjs\/rust-plugin/);
  } finally {
    process.chdir(previous);
    fs.rmSync(project, { recursive: true, force: true });
  }
});
