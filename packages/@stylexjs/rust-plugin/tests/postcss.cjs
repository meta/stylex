/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// @stylexjs/postcss-plugin with `compiler: 'rust'`, and its loader for Next (webpack and
// Turbopack). The CSS and class names must match `compiler: 'babel'`.
//   node tests/postcss.cjs

const { test, before, after } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { stripVTControlCharacters } = require('node:util');
const postcss = require('postcss');
const { runLoaders } = require('loader-runner');

const createPlugin = require('../../postcss-plugin/src/plugin');
const loaderPath = require.resolve('../../postcss-plugin/src/loader');
const loader = require(loaderPath);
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
  'plain.ts': 'export const answer: number = 42;\n',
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

const classNames = (code) => [...new Set(code.match(/\bx[0-9a-z]{5,9}\b/g))].sort();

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

test('.ts files parse angle-bracket type assertions on the direct and Babel plugin paths', async () => {
  fs.mkdirSync(path.join(project, 'assertion'));
  fs.writeFileSync(
    path.join(project, 'assertion/size.ts'),
    `import * as stylex from '@stylexjs/stylex';
export const size = <number>input;
export const styles = stylex.create({ root: { color: 'red' } });
`,
  );
  try {
    const options = { ...stylexOptions, include: ['assertion/*.ts'] };
    const expected = await collectCSS({ compiler: 'babel', ...options });
    assert.ok(expected.includes('color:red'));
    const direct = await collectWithSpy({ compiler: 'rust', ...options });
    assert.equal(direct.direct, 1);
    assert.equal(direct.css, expected);
    const noop = () => ({ visitor: {} });
    const viaBabel = await collectWithSpy({ compiler: 'rust', ...options, babelConfig: { plugins: [noop] } });
    assert.equal(viaBabel.direct, 0);
    assert.equal(viaBabel.css, expected);
  } finally {
    fs.rmSync(path.join(project, 'assertion'), { recursive: true });
  }
});

// webpack's loader runner, with the `getOptions` webpack adds to it.
function webpackLoader(file, options) {
  return new Promise((resolve, reject) => {
    runLoaders(
      {
        resource: path.join(project, file),
        loaders: [{ loader: loaderPath, options }],
        context: {
          getOptions() {
            return this.query;
          },
        },
        readResource: fs.readFile,
      },
      (error, result) => (error ? reject(error) : resolve({ code: String(result.result[0]), map: result.result[1] })),
    );
  });
}

// The parts of the loader API Turbopack implements.
function turbopackLoader(file, options) {
  let output;
  loader.call(
    {
      getOptions: () => options,
      resourcePath: path.join(project, file),
      callback(error, code, map) {
        if (error) throw error;
        output = { code, map };
      },
    },
    files[file],
  );
  return output;
}

for (const [name, run] of [
  ['webpack', webpackLoader],
  ['Turbopack', turbopackLoader],
]) {
  test(`the loader compiles StyleX files with transformSync (${name})`, async () => {
    const options = { compiler: 'rust', ...stylexOptions, dev: false };
    const css = await collectCSS(options);
    for (const file of ['Button.tsx', 'App.js']) {
      const direct = spy('transformSync');
      let output;
      try {
        output = await run(file, options);
      } finally {
        direct.restore();
      }
      assert.equal(direct.count, 1);
      const expected = rust.transformSync(files[file], {
        ...options,
        filename: path.join(project, file),
        flow: file.endsWith('.js') ? 'detect' : false,
      });
      assert.equal(output.code, expected.code);
      assert.equal(output.map.version, 3);
      assert.ok(output.map.mappings.length > 0);
      const names = classNames(output.code);
      assert.ok(names.length > 0);
      for (const className of names) assert.ok(css.includes(`.${className}`), `${className} is in the CSS`);
    }
  });

  test(`the loader passes other files through (${name})`, async () => {
    const direct = spy('transformSync');
    try {
      const output = await run('plain.ts', { compiler: 'rust' });
      assert.equal(output.code, files['plain.ts']);
      assert.equal(output.map, undefined);
    } finally {
      direct.restore();
    }
    assert.equal(direct.count, 0);
  });
}

test('a StyleX error on the direct path is reported as the Babel path reports it', () => {
  const code = "import * as stylex from '@stylexjs/stylex';\nexport const styles = stylex.create({ root: { color: someVar } });\n";
  const error = (compiler) => {
    try {
      loader.call(
        {
          getOptions: () => ({ compiler, ...stylexOptions }),
          resourcePath: path.join(project, 'bad.tsx'),
          callback(e) {
            if (e) throw e;
          },
        },
        code,
      );
    } catch (e) {
      return e;
    }
    assert.fail(`compiler: '${compiler}' accepted the file`);
  };
  const expected = error('babel');
  const actual = error('rust');
  // Code frames are colored when the terminal supports it.
  assert.match(stripVTControlCharacters(expected.message), /bad\.tsx: Referenced constant is not defined\.\n.*\n> 2 \|/);
  assert.equal(actual.message, expected.message);
  assert.equal(actual.code, expected.code);
});

test('the loader looks up the project Babel config once per directory', async () => {
  const dir = path.join(project, 'cached');
  fs.mkdirSync(dir);
  try {
    const options = { compiler: 'rust', ...stylexOptions, dev: false, cwd: project };
    const run = (file) =>
      loader.call(
        { getOptions: () => ({ ...options }), resourcePath: path.join(dir, file), callback() {} },
        files['Button.tsx'],
      );
    const direct = spy('transformSync');
    try {
      run('a.tsx');
      // Babel would see this config from now on. The loader keeps its answer for the directory.
      fs.writeFileSync(path.join(dir, '.babelrc'), '{}');
      run('b.tsx');
      assert.equal(direct.count, 2, 'both files took the direct path');
    } finally {
      direct.restore();
    }
  } finally {
    fs.rmSync(dir, { recursive: true });
  }
});
