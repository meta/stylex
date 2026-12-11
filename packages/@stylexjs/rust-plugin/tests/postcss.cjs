/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// @stylexjs/postcss-plugin with `compiler: 'rust'`: the direct path, the Babel plugin path when
// other Babel plugins or a project babel.config apply, and Flow `.js` files without a pragma.
// The CSS must match `compiler: 'babel'`.
//   node tests/postcss.cjs

const { test, before, after } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const postcss = require('postcss');

const createPlugin = require('../../postcss-plugin/src/plugin');
// The same module the plugin loads from the project.
const rust = require('../js/index.js');

const stylexOptions = {
  runtimeInjection: false,
  unstable_moduleResolution: { type: 'haste' },
};

const files = {
  'Button.tsx': `
import * as stylex from '@stylexjs/stylex';
import { colors } from './tokens.stylex';
export const styles = stylex.create({
  root: { color: colors.primary, paddingInline: 4 },
  hover: { color: { default: null, ':hover': 'blue' } },
});
export function Button<T>(props: { value: T }) {
  return <button {...stylex.props(styles.root, styles.hover)} />;
}
`,
  'tokens.stylex.ts': `
import * as stylex from '@stylexjs/stylex';
export const colors = stylex.defineVars({ primary: 'black' });
`,
  // Flow without a pragma.
  'App.js': `
import * as stylex from '@stylexjs/stylex';
type Props = {| +size: ?number |};
export const styles = stylex.create({ root: { margin: 8 } });
export default function App(props: Props) {
  return <div {...stylex.props(styles.root)} />;
}
`,
};

let project;
before(() => {
  project = fs.mkdtempSync(path.join(os.tmpdir(), 'stylex-postcss-rust-'));
  fs.writeFileSync(path.join(project, 'package.json'), '{"private":true}');
  fs.mkdirSync(path.join(project, 'node_modules/@stylexjs'), { recursive: true });
  fs.symlinkSync(path.resolve(__dirname, '..'), path.join(project, 'node_modules/@stylexjs/rust-plugin'), 'junction');
  for (const [name, code] of Object.entries(files)) fs.writeFileSync(path.join(project, name), code);
});
after(() => fs.rmSync(project, { recursive: true, force: true }));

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

async function collectCSS(options) {
  const plugin = createPlugin()({ cwd: project, include: ['*.{js,ts,tsx}'], useCSSLayers: true, ...options });
  const result = await postcss([plugin]).process('@stylex;', { from: path.join(project, 'input.css') });
  return result.css;
}

// Collects with a spy on transformSync: the CSS and how many files took the direct path.
async function collectWithSpy(options) {
  const direct = spy('transformSync');
  try {
    return { css: await collectCSS(options), direct: direct.count };
  } finally {
    direct.restore();
  }
}

for (const dev of [false, true]) {
  test(`compiler: 'rust' collects the same CSS as compiler: 'babel' (dev: ${dev})`, async () => {
    const options = { ...stylexOptions, dev };
    const expected = await collectCSS({ compiler: 'babel', ...options });
    const legacy = await collectCSS({
      babelConfig: {
        babelrc: false,
        parserOpts: { plugins: ['typescript', 'jsx'] },
        plugins: [[require('@stylexjs/babel-plugin'), options]],
      },
      include: ['*.{ts,tsx}'],
    });
    const actual = await collectWithSpy({ compiler: 'rust', ...options });
    assert.ok(expected.includes('margin:8px'));
    assert.equal(actual.direct, 3, 'the StyleX files took the direct path');
    assert.equal(actual.css, expected);
    // The legacy setup can't parse the Flow file, so compare without it.
    assert.equal(await collectCSS({ compiler: 'rust', ...options, include: ['*.{ts,tsx}'] }), legacy);
  });
}

test('the Babel plugin path runs with other Babel plugins, and configFile: false skips the project config', async () => {
  fs.writeFileSync(path.join(project, 'babel.config.js'), 'module.exports = { plugins: [] };');
  try {
    const expected = await collectCSS({ compiler: 'babel', ...stylexOptions });
    const withConfig = await collectWithSpy({ compiler: 'rust', ...stylexOptions });
    assert.equal(withConfig.direct, 0, 'a project babel.config applies');
    assert.equal(withConfig.css, expected);
    const configOff = await collectWithSpy({ compiler: 'rust', ...stylexOptions, babelConfig: { configFile: false } });
    assert.equal(configOff.direct, 3);
    assert.equal(configOff.css, expected);
  } finally {
    fs.rmSync(path.join(project, 'babel.config.js'));
  }
  const noop = () => ({ visitor: {} });
  const withPlugin = await collectWithSpy({ compiler: 'rust', ...stylexOptions, babelConfig: { plugins: [noop] } });
  assert.equal(withPlugin.direct, 0);
  assert.equal(withPlugin.css, await collectCSS({ compiler: 'babel', ...stylexOptions }));
});
