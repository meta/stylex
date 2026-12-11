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
const loader = require('../src/loader');
const { withStylex } = require('../src/next');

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
  cwd = fs.mkdtempSync(path.join(os.tmpdir(), 'stylex-postcss-next-'));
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

// Calls the loader with the parts of the loader API Turbopack implements.
function runLoader(options, code, inputSourceMap) {
  let output;
  loader.call(
    {
      getOptions: () => options,
      resourcePath: path.join(cwd, 'styles.tsx'),
      callback: (error, ...rest) => {
        if (error) throw error;
        output = rest;
      },
    },
    code,
    inputSourceMap,
  );
  return output;
}

describe('loader', () => {
  test('compiles StyleX files with the classes the PostCSS plugin collects', async () => {
    const options = { compiler: 'babel', ...stylexOptions };
    const [code, map] = runLoader(options, source);
    const className = code.match(/"(x[a-z0-9]+)"/)[1];
    expect(code).not.toContain('stylex.create');
    expect(map.sources).toEqual(['styles.tsx']);
    expect(await collectCSS(options)).toContain(`.${className}{color:red}`);
  });

  test('passes other files through with their source map', () => {
    const inputMap = { version: 3, sources: ['a.ts'], mappings: '' };
    const code = 'export const a = 1;\n';
    expect(runLoader({}, code, inputMap)).toEqual([code, inputMap]);
  });
});

describe('withStylex', () => {
  const cwdBefore = process.cwd();
  afterEach(() => process.chdir(cwdBefore));

  function writePostcssConfig(options) {
    fs.writeFileSync(
      path.join(cwd, 'postcss.config.js'),
      `module.exports = ${JSON.stringify({
        plugins: { '@stylexjs/postcss-plugin': options },
      })};`,
    );
    process.chdir(cwd);
  }

  test('reads the options from the PostCSS config and adds the loader', () => {
    writePostcssConfig({ compiler: 'rust', useCSSLayers: true });
    const existingRule = { loaders: ['other-loader'] };
    const config = withStylex({
      reactStrictMode: true,
      webpack: (webpackConfig) => ({ ...webpackConfig, touched: true }),
      turbopack: {
        rules: {
          '*.svg': existingRule,
          '*.{js,jsx,mjs,cjs,ts,tsx,mts,cts}': existingRule,
        },
      },
    });
    expect(config.reactStrictMode).toBe(true);

    const webpackConfig = config.webpack(
      { module: { rules: [] } },
      { dev: true },
    );
    expect(webpackConfig.touched).toBe(true);
    const [rule] = webpackConfig.module.rules;
    expect(rule.enforce).toBe('pre');
    expect(rule.test.test('/app/page.tsx')).toBe(true);
    expect(rule.use[0]).toEqual({
      loader: require.resolve('../src/loader'),
      options: { dev: true, compiler: 'rust', useCSSLayers: true },
    });

    const { rules } = config.turbopack;
    expect(rules['*.svg']).toBe(existingRule);
    const [devRule, prodRule, kept] =
      rules['*.{js,jsx,mjs,cjs,ts,tsx,mts,cts}'];
    expect(devRule.condition).toEqual({
      all: [{ not: 'foreign' }, 'development'],
    });
    expect(devRule.loaders[0].options.dev).toBe(true);
    expect(prodRule.loaders[0].options.dev).toBe(false);
    expect(kept).toBe(existingRule);
  });

  test('takes explicit options', () => {
    const config = withStylex({}, { compiler: 'babel', dev: false });
    const [rule] = config.webpack({ module: { rules: [] } }, { dev: true })
      .module.rules;
    expect(rule.use[0].options).toEqual({ compiler: 'babel', dev: false });
  });

  test('needs a StyleX entry with compiler set', () => {
    writePostcssConfig({ include: ['*.tsx'] });
    expect(() => withStylex({})).toThrow("compiler: 'babel' or 'rust'");
  });
});
