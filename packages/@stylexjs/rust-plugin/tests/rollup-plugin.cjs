/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// @stylexjs/rollup-plugin with `compiler: 'rust'`: the direct path, the Babel plugin path when
// other Babel plugins or a project babel.config apply, babelConfig.configFile: false,
// processStylexRules, syntax errors and the option check. CSS and class names must match
// `compiler: 'babel'`.
// Needs the rollup plugin's lib (`npm run build --workspace=@stylexjs/rollup-plugin`).
//   node tests/rollup-plugin.cjs

const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { stripVTControlCharacters } = require('node:util');

const stylexPlugin = require('../../rollup-plugin/lib/index.js').default;
// The same module the plugin loads from this package (`requireFromCwd`).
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
  return stylexPlugin({
    compiler,
    dev: false,
    unstable_moduleResolution: { type: 'haste' },
    lightningcssOptions: { minify: false },
    ...extra,
  });
}

// Compiles one file with a fresh plugin: the transform result, the emitted CSS and the class
// names in the output.
async function compile(compiler, code, id, extra) {
  const p = plugin(compiler, extra);
  p.buildStart();
  const result = await p.transform.call({ meta: { watchMode: false } }, code, id);
  let css = '';
  p.generateBundle.call({ emitFile: (file) => (css = file.source) });
  const classNames = [...new Set(result.code.match(/\bx[0-9a-z]{5,9}\b/g))].sort();
  return { result, css, classNames };
}

// Runs `fn` in a temporary project with @stylexjs/rust-plugin installed and, if given, a
// babel.config.js.
async function inProject(babelConfig, fn) {
  const project = fs.mkdtempSync(path.join(os.tmpdir(), 'stylex-rollup-'));
  const previous = process.cwd();
  try {
    fs.writeFileSync(path.join(project, 'package.json'), '{"private":true}');
    fs.mkdirSync(path.join(project, 'node_modules/@stylexjs'), { recursive: true });
    fs.symlinkSync(path.resolve(__dirname, '..'), path.join(project, 'node_modules/@stylexjs/rust-plugin'), 'junction');
    if (babelConfig != null) fs.writeFileSync(path.join(project, 'babel.config.js'), babelConfig);
    process.chdir(project);
    await fn(project);
  } finally {
    process.chdir(previous);
    fs.rmSync(project, { recursive: true, force: true });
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

const typed = `
import * as stylex from '@stylexjs/stylex';
type Size = number;
const size: Size = 4;
const fade = stylex.keyframes({ from: { opacity: 0 }, to: { opacity: 1 } });
export const styles = stylex.create({
  root: { animationName: fade, padding: size },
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
type Props = {| +size: ?number |};
export const styles = stylex.create({ root: { color: 'red', padding: 4 } });
export default function App(props: Props): Node {
  return <div {...stylex.props(styles.root)} />;
}
`;

const projectConfig = `module.exports = { plugins: [({ types: t }) => ({ visitor: { Program: {
  exit(p) { p.pushContainer('body', t.expressionStatement(t.stringLiteral('project config'))); },
} } })] };`;

for (const [name, code, id] of [
  ['basic', basic, '/virtual/basic.js'],
  ['TSX', typed, '/virtual/Box.tsx'],
  ['Flow .js without a pragma', flow, '/virtual/App.js'],
]) {
  test(`direct path matches compiler: 'babel': ${name}`, async () => {
    const expected = await compile('babel', code, id);
    const direct = spy('transformSync');
    let actual;
    try {
      actual = await compile('rust', code, id);
    } finally {
      direct.restore();
    }
    assert.equal(direct.count, 1, 'compiled with transformSync');
    assert.ok(expected.css.length > 0);
    assert.equal(actual.css, expected.css);
    assert.deepEqual(actual.result.meta.stylex, expected.result.meta.stylex);
    assert.deepEqual(actual.classNames, expected.classNames);
    assert.ok(!actual.result.code.includes('stylex.create('));
    assert.equal(actual.result.map.version, 3);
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
  assert.match(expected.css, /color: green/);
  assert.equal(actual.css, expected.css);
  assert.deepEqual(actual.classNames, expected.classNames);
});

test('the Babel plugin path runs when a project babel.config applies', async () => {
  await inProject(projectConfig, async (project) => {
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
  });
});

test('configFile: false keeps the direct path with a project babel.config', async () => {
  await inProject(projectConfig, async (project) => {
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
  });
});

test('a syntax error is reported as the Babel path reports it', async () => {
  const code = "import * as stylex from '@stylexjs/stylex';\nconst = 1;";
  const transform = (compiler) =>
    plugin(compiler)
      .transform.call({ meta: { watchMode: false } }, code, '/virtual/bad.js')
      .then(
        () => assert.fail(`compiler: '${compiler}' accepted the file`),
        (e) => e,
      );
  const expected = await transform('babel');
  const actual = await transform('rust');
  assert.equal(expected.code, 'BABEL_PARSE_ERROR');
  assert.equal(actual.code, expected.code);
  assert.equal(actual.message, expected.message);
});

test('a StyleX error is reported as the Babel path reports it, with a code frame', async () => {
  const code = "import * as stylex from '@stylexjs/stylex';\nexport const styles = stylex.create({ root: { color: someVar } });\n";
  const transform = (compiler) =>
    plugin(compiler)
      .transform.call({ meta: { watchMode: false } }, code, '/virtual/undefined-const.tsx')
      .then(
        () => assert.fail(`compiler: '${compiler}' accepted the file`),
        (e) => e,
      );
  const expected = await transform('babel');
  const actual = await transform('rust');
  // Code frames are colored when the terminal supports it.
  assert.match(stripVTControlCharacters(expected.message), /Referenced constant is not defined\.\n.*\n> 2 \|/);
  assert.equal(actual.message, expected.message);
  assert.equal(actual.code, expected.code);
});

test('the project babel.config is looked up once per build', async () => {
  await inProject(null, async (project) => {
    const p = plugin('rust');
    const ctx = { meta: { watchMode: false } };
    const direct = spy('transformSync');
    try {
      p.buildStart();
      await p.transform.call(ctx, basic, path.join(project, 'src/a.js'));
      // Babel would see this config from now on. The plugin keeps its answer until the next build.
      fs.writeFileSync(path.join(project, 'babel.config.js'), 'module.exports = {};');
      await p.transform.call(ctx, basic, path.join(project, 'src/b.js'));
      assert.equal(direct.count, 2, 'both files took the direct path');
      p.buildStart();
      await p.transform.call(ctx, basic, path.join(project, 'src/c.js'));
      assert.equal(direct.count, 2, 'the next build sees the config');
    } finally {
      direct.restore();
    }
  });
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
  const project = fs.mkdtempSync(path.join(os.tmpdir(), 'stylex-rollup-'));
  const previous = process.cwd();
  try {
    fs.writeFileSync(path.join(project, 'package.json'), '{"private":true}');
    process.chdir(project);
    await assert.rejects(
      compile('rust', basic, path.join(project, 'a.js')),
      /compiler: 'rust' needs @stylexjs\/rust-plugin/,
    );
  } finally {
    process.chdir(previous);
    fs.rmSync(project, { recursive: true, force: true });
  }
});
