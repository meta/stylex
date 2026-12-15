/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// @stylexjs/unplugin with `compiler: 'rust'`: the direct path, the Babel plugin path when other
// Babel plugins or a project babel.config apply, processStylexRules, Flow `.js` files without a
// pragma, syntax errors and the option check. CSS and class names must match `compiler: 'babel'`.
// Needs the unplugin's lib (`npm run build --workspace=@stylexjs/unplugin`).
//   node tests/unplugin.cjs

const { test, beforeEach } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { stripVTControlCharacters } = require('node:util');

const { unpluginFactory } = require('../../unplugin/lib/core.js');
// The same module the unplugin loads from this package (`requireFromCwd`).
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

function plugin(compiler, extra = {}) {
  const result = unpluginFactory(
    {
      compiler,
      dev: false,
      devPersistToDisk: false,
      runtimeInjection: false,
      unstable_moduleResolution: { type: 'haste' },
      ...extra,
    },
    { framework: 'vite' },
  );
  result.buildStart();
  return result;
}

function clearStore() {
  globalThis.__stylex_unplugin_store?.rulesById.clear();
}

beforeEach(clearStore);

// Compiles one file with a fresh plugin: the transform result, the collected CSS, the rules
// stored for the file, and the class names in the output.
async function compile(compiler, code, id, extra) {
  clearStore();
  const p = plugin(compiler, extra);
  const result = await p.transform(code, id);
  const css = p.__stylexCollectCss();
  const rules = p.__stylexGetSharedStore().rulesById.get(id);
  const classNames = [...new Set(result.code.match(/\bx[0-9a-z]{5,9}\b/g))].sort();
  clearStore();
  return { result, css, rules, classNames };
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
const fade = stylex.keyframes({ from: { opacity: 0 }, to: { opacity: 1 } });
export const styles = stylex.create({
  root: { animationName: fade, padding: size, margin: stylex.firstThatWorks('1rem', '8px') },
  dynamic: (height: number) => ({ height }),
});
export function Box<T>(props: { value: T }) {
  return <div {...stylex.props(styles.root, styles.dynamic(10))} />;
}
`;

// Flow without a pragma: Babel's flow plugin parses these types in any `.js` file.
const flow = `
import * as stylex from '@stylexjs/stylex';
import type { Node } from 'react';
opaque type Id = string;
type Props = {| +size: ?number, label?: string |};
const pick = <T>(x: T): T => x;
function wrap(x: mixed): Array<string> { return [(x: any)]; }
export const styles = stylex.create({ root: { color: 'red', padding: pick(4) } });
export default function App(props: Props): Node {
  return <div {...stylex.props(styles.root)} />;
}
`;

// Without a pragma, Babel's flow plugin reads `a<b>(c)` as comparisons, not type arguments.
const comparison = `
import * as stylex from '@stylexjs/stylex';
const a = 1, b = 2, c = 0;
export const styles = stylex.create({ root: { zIndex: a<b>(c) ? 5 : 7 } });
`;

const fixtures = [
  ['basic', basic, '/virtual/basic.js', {}],
  ['dev class names', basic, '/virtual/Basic.jsx', { dev: true }],
  ['defineVars and createTheme', tokens, '/virtual/tokens.stylex.ts', {}],
  ['keyframes, firstThatWorks and dynamic styles in TSX', typed, '/virtual/Box.tsx', {}],
  ['Flow .js without a pragma', flow, '/virtual/App.js', {}],
  ['f<T>(x) in a .js file without a pragma', comparison, '/virtual/compare.js', {}],
  ['TSX parse of a .ts file with JSX', `${typed}\nexport const el = <div />;`, '/virtual/el.ts', {}],
];

for (const [name, code, id, extra] of fixtures) {
  test(`direct path matches compiler: 'babel': ${name}`, async () => {
    const expected = await compile('babel', code, id, extra);
    const direct = spy('transformSync');
    let actual;
    try {
      actual = await compile('rust', code, id, extra);
    } finally {
      direct.restore();
    }
    assert.equal(direct.count, 1, 'compiled with transformSync');
    assert.ok(expected.css.length > 0);
    assert.equal(actual.css, expected.css);
    assert.deepEqual(actual.rules, expected.rules);
    assert.deepEqual(actual.classNames, expected.classNames);
    assert.ok(!actual.result.code.includes('stylex.create('));
    assert.equal(actual.result.map.version, 3);
    assert.ok(actual.result.map.mappings.length > 0);
  });
}

test("collected rules go through the Rust compiler's processStylexRules", async () => {
  const processRules = spy('processStylexRules');
  try {
    const expected = await compile('babel', basic, '/virtual/basic.js');
    assert.equal(processRules.count, 0);
    const actual = await compile('rust', basic, '/virtual/basic.js');
    assert.equal(processRules.count, 1);
    assert.equal(actual.css, expected.css);
  } finally {
    processRules.restore();
  }
});

test('the Babel plugin path runs when other Babel plugins are configured', async () => {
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
  const babelConfig = { plugins: [recolor] };
  const expected = await compile('babel', basic, '/virtual/basic.js', { babelConfig });
  const direct = spy('transformSync');
  const before = rust.transformCount();
  let actual;
  try {
    actual = await compile('rust', basic, '/virtual/basic.js', { babelConfig });
  } finally {
    direct.restore();
  }
  assert.equal(direct.count, 0, 'not the direct path');
  assert.equal(rust.transformCount(), before + 1, 'compiled by @stylexjs/rust-plugin/babel');
  assert.ok(expected.css.includes('color:green') || expected.css.includes('color: green'));
  assert.equal(actual.css, expected.css);
  assert.deepEqual(actual.rules, expected.rules);
  assert.deepEqual(actual.classNames, expected.classNames);
});

test('the Babel plugin path runs when a project babel.config applies', async () => {
  const project = fs.mkdtempSync(path.join(os.tmpdir(), 'stylex-unplugin-'));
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
    const id = path.join(project, 'src/component.js');
    const expected = await compile('babel', basic, id);
    const direct = spy('transformSync');
    let actual;
    try {
      actual = await compile('rust', basic, id);
    } finally {
      direct.restore();
    }
    assert.equal(direct.count, 0, 'not the direct path');
    assert.ok(expected.result.code.includes('"project config"'));
    assert.ok(actual.result.code.includes('"project config"'));
    assert.equal(actual.css, expected.css);
  } finally {
    process.chdir(previous);
    fs.rmSync(project, { recursive: true, force: true });
  }
});

test('configFile: false keeps the direct path with a project babel.config', async () => {
  const project = fs.mkdtempSync(path.join(os.tmpdir(), 'stylex-unplugin-'));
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
    const id = path.join(project, 'src/component.js');
    const babelConfig = { configFile: false };
    const expected = await compile('babel', basic, id, { babelConfig });
    const direct = spy('transformSync');
    let actual;
    try {
      actual = await compile('rust', basic, id, { babelConfig });
    } finally {
      direct.restore();
    }
    assert.equal(direct.count, 1, 'the direct path');
    assert.ok(!expected.result.code.includes('"project config"'));
    assert.ok(!actual.result.code.includes('"project config"'));
    assert.equal(actual.css, expected.css);
    assert.deepEqual(actual.rules, expected.rules);
  } finally {
    process.chdir(previous);
    fs.rmSync(project, { recursive: true, force: true });
  }
});

test('a syntax error is reported as the Babel path reports it', async () => {
  for (const [code, id] of [
    ["import * as stylex from '@stylexjs/stylex';\nconst = 1;", '/virtual/bad.js'],
    ["import * as stylex from '@stylexjs/stylex';\nlet x: = 1;", '/virtual/bad.tsx'],
  ]) {
    const expected = await plugin('babel').transform(code, id).then(
      () => assert.fail('the Babel path accepted the file'),
      (e) => e,
    );
    const actual = await plugin('rust').transform(code, id).then(
      () => assert.fail('the Rust path accepted the file'),
      (e) => e,
    );
    assert.equal(expected.code, 'BABEL_PARSE_ERROR');
    assert.equal(actual.code, expected.code);
    assert.equal(actual.constructor, expected.constructor);
    assert.equal(actual.message, expected.message);
    assert.deepEqual(actual.loc, expected.loc);
  }
});

test('a StyleX error is reported as the Babel path reports it, with a code frame', async () => {
  const code = "import * as stylex from '@stylexjs/stylex';\nexport const styles = stylex.create({ root: { color: someVar } });\n";
  const id = '/virtual/undefined-const.tsx';
  const expected = await plugin('babel').transform(code, id).then(
    () => assert.fail('the Babel path accepted the file'),
    (e) => e,
  );
  const actual = await plugin('rust').transform(code, id).then(
    () => assert.fail('the Rust path accepted the file'),
    (e) => e,
  );
  // Code frames are colored when the terminal supports it.
  assert.match(stripVTControlCharacters(expected.message), /Referenced constant is not defined\.\n.*\n> 2 \|/);
  assert.equal(actual.message, expected.message);
  assert.equal(actual.code, expected.code);
});

test('the project babel.config is looked up once per build', async () => {
  const project = fs.mkdtempSync(path.join(os.tmpdir(), 'stylex-unplugin-'));
  const previous = process.cwd();
  try {
    fs.writeFileSync(path.join(project, 'package.json'), '{"private":true}');
    fs.mkdirSync(path.join(project, 'node_modules/@stylexjs'), { recursive: true });
    fs.symlinkSync(path.resolve(__dirname, '..'), path.join(project, 'node_modules/@stylexjs/rust-plugin'), 'junction');
    process.chdir(project);
    const p = plugin('rust');
    const direct = spy('transformSync');
    try {
      await p.transform(basic, path.join(project, 'src/a.js'));
      // Babel would see this config from now on. The plugin keeps its answer until the next build.
      fs.writeFileSync(path.join(project, 'babel.config.js'), 'module.exports = {};');
      await p.transform(basic, path.join(project, 'src/b.js'));
      assert.equal(direct.count, 2, 'both files took the direct path');
      p.buildStart();
      await p.transform(basic, path.join(project, 'src/c.js'));
      assert.equal(direct.count, 2, 'the next build sees the config');
    } finally {
      direct.restore();
    }
  } finally {
    process.chdir(previous);
    fs.rmSync(project, { recursive: true, force: true });
  }
});

test('an invalid compiler value throws a TypeError', () => {
  for (const value of ['swc', null, 1]) {
    assert.throws(() => plugin(value), {
      name: 'TypeError',
      message: /compiler must be 'babel' or 'rust'/,
    });
  }
});

test("compiler: 'rust' without @stylexjs/rust-plugin installed fails clearly", async () => {
  const project = fs.mkdtempSync(path.join(os.tmpdir(), 'stylex-unplugin-'));
  const previous = process.cwd();
  try {
    fs.writeFileSync(path.join(project, 'package.json'), '{"private":true}');
    process.chdir(project);
    const p = plugin('rust');
    await assert.rejects(p.transform(basic, path.join(project, 'a.js')), /compiler: 'rust' needs @stylexjs\/rust-plugin/);
  } finally {
    process.chdir(previous);
    fs.rmSync(project, { recursive: true, force: true });
  }
});
