/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

const { spawnSync } = require('node:child_process');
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
function runLoader(options, code, inputSourceMap, context = {}) {
  let output;
  loader.call(
    {
      ...context,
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

  test('skips the source map when the bundler does not want one', () => {
    const options = { compiler: 'babel', ...stylexOptions };
    const [code, map] = runLoader(options, source, undefined, {
      sourceMap: false,
    });
    expect(code).not.toContain('stylex.create');
    expect(map).toBeUndefined();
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

  test('wraps a Next config function', async () => {
    const config = withStylex(
      async (phase) => ({
        reactStrictMode: phase === 'phase-production-build',
      }),
      { compiler: 'babel' },
    );
    const resolved = await config('phase-production-build', {});
    expect(resolved.reactStrictMode).toBe(true);
    const [rule] = resolved.webpack({ module: { rules: [] } }, { dev: false })
      .module.rules;
    expect(rule.use[0].options).toEqual({ dev: false, compiler: 'babel' });
  });

  test('imports an ESM PostCSS config that require() cannot load', () => {
    fs.writeFileSync(
      path.join(cwd, 'postcss.config.mjs'),
      `await Promise.resolve();
export default {
  plugins: { '@stylexjs/postcss-plugin': { compiler: 'rust', useCSSLayers: true } },
};
`,
    );
    // A child process, since Jest needs a flag for import().
    const script = `
const { withStylex } = require(${JSON.stringify(require.resolve('../src/next'))});
const config = withStylex({ reactStrictMode: true });
Promise.resolve(config('phase-production-build', {})).then((resolved) => {
  const [rule] = resolved.webpack({ module: { rules: [] } }, { dev: false }).module.rules;
  console.log(JSON.stringify({ type: typeof config, strict: resolved.reactStrictMode, options: rule.use[0].options }));
});
`;
    const child = spawnSync(process.execPath, ['-e', script], {
      cwd,
      encoding: 'utf8',
    });
    expect(child.stderr).toBe('');
    expect(JSON.parse(child.stdout)).toEqual({
      type: 'function',
      strict: true,
      options: { dev: false, compiler: 'rust', useCSSLayers: true },
    });
  });

  function matches(condition, file) {
    if (condition instanceof RegExp) return condition.test(file);
    if (condition === 'foreign') return /(^|\/)node_modules\//.test(file);
    if (typeof condition === 'string') return condition === 'production';
    const { and = [], all = [], any, not, path: pathCondition } = condition;
    return (
      [...and, ...all].every((c) => matches(c, file)) &&
      (any == null || any.some((c) => matches(c, file))) &&
      (not == null || ![].concat(not).some((c) => matches(c, file))) &&
      (pathCondition == null || matches(pathCondition, file))
    );
  }

  test('runs the loader on StyleX dependencies and transpilePackages', () => {
    const writeJSON = (file, json) => {
      fs.mkdirSync(path.dirname(path.join(cwd, file)), { recursive: true });
      fs.writeFileSync(path.join(cwd, file), JSON.stringify(json));
    };
    writeJSON('package.json', {
      dependencies: { 'stylex-lib': '1.0.0', react: '1.0.0' },
    });
    writeJSON('node_modules/stylex-lib/package.json', {
      name: 'stylex-lib',
      dependencies: { '@stylexjs/stylex': '0.19.2' },
    });
    writeJSON('node_modules/react/package.json', { name: 'react' });
    process.chdir(cwd);
    const config = withStylex(
      { transpilePackages: ['@acme/ui'] },
      { compiler: 'babel' },
    );
    const [rule] = config.webpack({ module: { rules: [] } }, { dev: false })
      .module.rules;
    const [, prodRule] =
      config.turbopack.rules['*.{js,jsx,mjs,cjs,ts,tsx,mts,cts}'];
    const compiled = (file) => [
      !matches(rule.exclude, path.join(cwd, file)),
      matches(prodRule.condition, file),
    ];
    for (const file of [
      'app/page.tsx',
      'node_modules/stylex-lib/src/Button.js',
      'node_modules/.pnpm/stylex-lib@1.0.0/node_modules/stylex-lib/index.js',
      'node_modules/@acme/ui/index.js',
    ]) {
      expect([file, ...compiled(file)]).toEqual([file, true, true]);
    }
    for (const file of [
      'node_modules/react/index.js',
      'node_modules/stylex-lib-other/index.js',
    ]) {
      expect([file, ...compiled(file)]).toEqual([file, false, false]);
    }
  });

  test('adds StyleX dependencies to transpilePackages', () => {
    const writeJSON = (file, json) => {
      fs.mkdirSync(path.dirname(path.join(cwd, file)), { recursive: true });
      fs.writeFileSync(path.join(cwd, file), JSON.stringify(json));
    };
    writeJSON('package.json', { dependencies: { 'stylex-lib': '1.0.0' } });
    writeJSON('node_modules/stylex-lib/package.json', {
      name: 'stylex-lib',
      dependencies: { '@stylexjs/stylex': '0.19.2' },
    });
    process.chdir(cwd);
    // Next loads node_modules packages outside transpilePackages unbundled on the server,
    // so the loader never sees them.
    expect(
      withStylex({ transpilePackages: ['@acme/ui'] }, { compiler: 'babel' })
        .transpilePackages,
    ).toEqual(['@acme/ui', 'stylex-lib']);
    expect(withStylex({}, { compiler: 'babel' }).transpilePackages).toEqual([
      'stylex-lib',
    ]);
  });

  test('leaves the packages the app externalizes out of transpilePackages', () => {
    const writeJSON = (file, json) => {
      fs.mkdirSync(path.dirname(path.join(cwd, file)), { recursive: true });
      fs.writeFileSync(path.join(cwd, file), JSON.stringify(json));
    };
    writeJSON('package.json', {
      dependencies: { 'stylex-lib': '1.0.0', 'stylex-lib-2': '1.0.0' },
    });
    for (const name of ['stylex-lib', 'stylex-lib-2']) {
      writeJSON(`node_modules/${name}/package.json`, {
        name,
        dependencies: { '@stylexjs/stylex': '0.19.2' },
      });
    }
    process.chdir(cwd);
    // Next throws when a package is in both lists.
    const external = withStylex(
      { serverExternalPackages: ['stylex-lib'] },
      { compiler: 'babel' },
    );
    expect(external.transpilePackages).toEqual(['stylex-lib-2']);
    // Next 14's name for serverExternalPackages.
    const next14 = withStylex(
      {
        experimental: {
          serverComponentsExternalPackages: ['stylex-lib', 'stylex-lib-2'],
        },
      },
      { compiler: 'babel' },
    );
    expect(next14).not.toHaveProperty('transpilePackages');
    // The loader still compiles them for the client.
    const [rule] = next14.webpack({ module: { rules: [] } }, { dev: false })
      .module.rules;
    expect(
      matches(rule.exclude, path.join(cwd, 'node_modules/stylex-lib/a.js')),
    ).toBe(false);
  });

  test('finds .postcssrc.json and .postcssrc.js as Next does', () => {
    const plugins = { '@stylexjs/postcss-plugin': { compiler: 'rust' } };
    process.chdir(cwd);
    fs.writeFileSync(
      path.join(cwd, '.postcssrc.json'),
      JSON.stringify({ plugins }),
    );
    const loaderOptions = (config) =>
      config.webpack({ module: { rules: [] } }, { dev: false }).module.rules[0]
        .use[0].options;
    expect(loaderOptions(withStylex({}))).toEqual({
      dev: false,
      compiler: 'rust',
    });
    fs.rmSync(path.join(cwd, '.postcssrc.json'));
    fs.writeFileSync(
      path.join(cwd, '.postcssrc.js'),
      `module.exports = ${JSON.stringify({ plugins })};`,
    );
    expect(loaderOptions(withStylex({}))).toEqual({
      dev: false,
      compiler: 'rust',
    });
  });

  test('drops undefined options, which Turbopack cannot serialize', () => {
    const config = withStylex(
      {},
      {
        compiler: 'rust',
        dev: undefined,
        debug: process.env.STYLEX_UNSET_FOR_TEST,
        unstable_moduleResolution: { type: 'commonJS', rootDir: undefined },
      },
    );
    const [devRule] =
      config.turbopack.rules['*.{js,jsx,mjs,cjs,ts,tsx,mts,cts}'];
    const { options } = devRule.loaders[0];
    // Next's check for serializable loader options.
    expect(JSON.parse(JSON.stringify(options))).toStrictEqual(options);
    expect(options).toEqual({
      dev: true,
      compiler: 'rust',
      unstable_moduleResolution: { type: 'commonJS' },
    });
  });

  function installNext(version) {
    const dir = path.join(cwd, 'node_modules', 'next');
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(
      path.join(dir, 'package.json'),
      JSON.stringify({ name: 'next', version }),
    );
    process.chdir(cwd);
  }

  test('writes the Turbopack rule in the format of Next 15', () => {
    installNext('15.5.6');
    const config = withStylex({}, { compiler: 'rust' });
    const loader = require.resolve('../src/loader');
    // Next 15 takes a map from built-in conditions to rules.
    expect(config.turbopack.rules['*.{js,jsx,mjs,cjs,ts,tsx,mts,cts}']).toEqual(
      {
        foreign: false,
        development: {
          loaders: [{ loader, options: { dev: true, compiler: 'rust' } }],
        },
        production: {
          loaders: [{ loader, options: { dev: false, compiler: 'rust' } }],
        },
      },
    );
  });

  test('reads the Next version from the Next project, not the StyleX cwd', () => {
    installNext('15.5.6');
    // A workspace root with another Next.
    const root = path.join(cwd, 'workspace');
    fs.mkdirSync(path.join(root, 'node_modules', 'next'), { recursive: true });
    fs.writeFileSync(
      path.join(root, 'node_modules', 'next', 'package.json'),
      JSON.stringify({ name: 'next', version: '16.0.0' }),
    );
    const config = withStylex({}, { compiler: 'rust', cwd: root });
    const rule = config.turbopack.rules['*.{js,jsx,mjs,cjs,ts,tsx,mts,cts}'];
    expect(Array.isArray(rule)).toBe(false);
    expect(rule.production.loaders[0].options).toEqual({
      dev: false,
      compiler: 'rust',
      cwd: root,
    });
  });

  test('adds the loader to a Next 15 rule for the same glob', () => {
    installNext('15.5.6');
    const glob = '*.{js,jsx,mjs,cjs,ts,tsx,mts,cts}';
    const loader = (dev) => ({
      loader: require.resolve('../src/loader'),
      options: { dev, compiler: 'rust' },
    });
    const rulesFor = (rule) =>
      withStylex(
        { turbopack: { rules: { [glob]: rule } } },
        { compiler: 'rust' },
      ).turbopack.rules[glob];
    // The StyleX loader comes last, so it runs first, as `enforce: 'pre'` does for webpack.
    expect(rulesFor(['user-loader'])).toEqual({
      foreign: { loaders: ['user-loader'] },
      development: { loaders: ['user-loader', loader(true)] },
      production: { loaders: ['user-loader', loader(false)] },
    });
    expect(rulesFor({ loaders: ['user-loader'], as: '*.js' })).toEqual({
      foreign: { loaders: ['user-loader'], as: '*.js' },
      development: { loaders: ['user-loader', loader(true)], as: '*.js' },
      production: { loaders: ['user-loader', loader(false)], as: '*.js' },
    });
    const conditional = { browser: { loaders: ['a'] }, default: false };
    expect(rulesFor(conditional)).toEqual({
      foreign: conditional,
      development: {
        browser: { loaders: ['a', loader(true)] },
        default: false,
      },
      production: {
        browser: { loaders: ['a', loader(false)] },
        default: false,
      },
    });

    // Other shapes keep the user's rule, with one warning.
    const warn = jest.spyOn(console, 'warn').mockImplementation(() => {});
    try {
      expect(rulesFor(false)).toBe(false);
      expect(rulesFor(false)).toBe(false);
      expect(warn).toHaveBeenCalledTimes(1);
      expect(warn.mock.calls[0][0]).toContain('Turbopack');
    } finally {
      warn.mockRestore();
    }
  });

  test('adds no Turbopack config before Next 15.3', () => {
    installNext('14.2.3');
    const config = withStylex({ reactStrictMode: true }, { compiler: 'rust' });
    // Next 14 warns about the unknown key.
    expect(config).not.toHaveProperty('turbopack');
    expect(config.reactStrictMode).toBe(true);
    expect(
      config.webpack({ module: { rules: [] } }, { dev: false }).module.rules,
    ).toHaveLength(1);
  });

  test('warns when Turbopack runs on a Next without the turbopack key', () => {
    installNext('15.2.0');
    const warn = jest.spyOn(console, 'warn').mockImplementation(() => {});
    process.env.TURBOPACK = '1';
    try {
      jest.isolateModules(() => {
        const { withStylex } = require('../src/next');
        // An app that configures experimental.turbo itself gets no warning.
        withStylex({ experimental: { turbo: {} } }, { compiler: 'rust' });
        expect(warn).not.toHaveBeenCalled();
        const config = withStylex({}, { compiler: 'rust' });
        expect(config).not.toHaveProperty('turbopack');
      });
      expect(warn).toHaveBeenCalledTimes(1);
      expect(warn.mock.calls[0][0]).toContain('Next.js 15.3');
    } finally {
      delete process.env.TURBOPACK;
      warn.mockRestore();
    }
  });

  test('needs a StyleX entry with compiler set', () => {
    writePostcssConfig({ include: ['*.tsx'] });
    expect(() => withStylex({})).toThrow("compiler: 'babel' or 'rust'");
  });
});
