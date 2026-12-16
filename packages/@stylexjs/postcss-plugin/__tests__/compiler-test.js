/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const postcss = require('postcss');
const createPlugin = require('../src/plugin');

const stylexOptions = {
  dev: false,
  runtimeInjection: false,
  unstable_moduleResolution: { type: 'haste' },
};
const source = `import * as stylex from '@stylexjs/stylex';
export const styles = stylex.create({ root: { color: 'red' } });
`;

let cwd;
beforeEach(() => {
  cwd = fs.mkdtempSync(path.join(os.tmpdir(), 'stylex-postcss-compiler-'));
  fs.writeFileSync(path.join(cwd, 'styles.tsx'), source);
});
afterEach(() => {
  fs.rmSync(cwd, { recursive: true, force: true });
});

async function collectCSS(options) {
  const plugin = createPlugin()({ cwd, include: ['*.tsx'], ...options });
  const result = await postcss([plugin]).process('@stylex;', {
    from: path.join(cwd, 'input.css'),
  });
  return result.css;
}

describe('compiler option', () => {
  test("compiler: 'babel' matches a Babel config with the StyleX plugin", async () => {
    const css = await collectCSS({ compiler: 'babel', ...stylexOptions });
    const legacy = await collectCSS({
      babelConfig: {
        babelrc: false,
        parserOpts: { plugins: ['typescript', 'jsx'] },
        plugins: [[require('@stylexjs/babel-plugin'), stylexOptions]],
      },
    });
    expect(css).toContain('color:red');
    expect(css).toBe(legacy);
  });

  test('parses angle-bracket type assertions in .ts, .mts and .cts files', async () => {
    for (const ext of ['ts', 'mts', 'cts']) {
      fs.writeFileSync(
        path.join(cwd, `assertion.${ext}`),
        `${source}export const size = <number>input;\n`,
      );
    }
    const css = await collectCSS({
      compiler: 'babel',
      ...stylexOptions,
      include: ['*.{ts,mts,cts}'],
    });
    expect(css).toContain('color:red');
  });

  test('rejects an unknown compiler', () => {
    expect(() => createPlugin()({ cwd, compiler: 'swc' })).toThrow(
      "compiler must be 'babel' or 'rust'",
    );
  });
});
