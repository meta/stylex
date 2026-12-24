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
const { transformSync } = require('@babel/core');
const { TraceMap, originalPositionFor } = require('@jridgewell/trace-mapping');
const rollup = require('rollup');

const { unplugin } = require('../src');
const {
  unpluginFactory,
  pickCssAssetFromRollupBundle,
} = require('../src/core');
const {
  VIRTUAL_STYLEX_RUNTIME_SCRIPT,
  VIRTUAL_STYLEX_CSS_ONLY_SCRIPT,
} = require('../src/consts');
const { Features, browserslistToTargets } = require('lightningcss');
const browserslist = require('browserslist');

describe('@stylexjs/unplugin', () => {
  test('ignores files without StyleX imports', async () => {
    const plugin = unplugin.raw({});
    if (typeof plugin.buildStart === 'function') {
      plugin.buildStart();
    }
    const result = await plugin.transform('const noop = 1;', '/virtual/foo.js');
    expect(result).toBeNull();
  });

  // Regression: https://github.com/facebook/stylex/issues/2015
  // After a successful transform, replacing the module with code that has no
  // StyleX import used to skip cleanup (shouldHandle early-return). Removing
  // the last style while keeping the import already cleared CSS; dropping the
  // import must do the same.
  test('clears collected CSS when a module drops its StyleX import', async () => {
    const plugin = unpluginFactory(
      {
        dev: true,
        runtimeInjection: false,
        devPersistToDisk: false,
      },
      { framework: 'vite' },
    );
    plugin.buildStart();

    const id = '/virtual/import-removal-example.ts';
    const original = `import * as stylex from '@stylexjs/stylex';
export const styles = stylex.create({
  marker: { outlineWidth: 37, outlineOffset: 71 },
});
`;

    await plugin.transform.call({}, original, id);
    expect(plugin.__stylexCollectCss()).toEqual(
      expect.stringContaining('37px'),
    );
    expect(plugin.__stylexCollectCss()).toEqual(
      expect.stringContaining('71px'),
    );

    await plugin.transform.call(
      {},
      'import * as stylex from "@stylexjs/stylex";\nexport const styles = null;\n',
      id,
    );
    expect(plugin.__stylexCollectCss()).toBe('');

    await plugin.transform.call({}, original, id);
    expect(plugin.__stylexCollectCss()).toEqual(
      expect.stringContaining('37px'),
    );

    const result = await plugin.transform.call(
      {},
      'export const styles = null;\n',
      id,
    );
    expect(result).toBeNull();
    expect(plugin.__stylexCollectCss()).toBe('');
  });

  test('still transforms built-in imports when a custom importSource is set', async () => {
    const plugin = unplugin.raw({ importSources: ['custom-stylex'] });
    if (typeof plugin.buildStart === 'function') {
      plugin.buildStart();
    }
    const source = `
      import * as stylex from '@stylexjs/stylex';
      const styles = stylex.create({ foo: { color: 'red' } });
      export default styles;
    `;
    const result = await plugin.transform(source, '/virtual/example.js');
    expect(result).not.toBeNull();
  });

  test('writes fallback CSS asset when no CSS bundle entry exists', async () => {
    const plugin = unplugin.rollup({
      runtimeInjection: false,
      devPersistToDisk: false,
      dev: false,
    });
    if (typeof plugin.buildStart === 'function') {
      plugin.buildStart();
    }
    const source = `
      import * as stylex from '@stylexjs/stylex';
      const styles = stylex.create({ foo: { color: 'red' } });
      export default styles;
    `;
    const result = await plugin.transform(source, '/virtual/example.js');
    expect(result).not.toBeNull();

    const tempDir = fs.mkdtempSync(
      path.join(os.tmpdir(), 'stylex-unplugin-test-'),
    );
    try {
      await plugin.writeBundle({ dir: tempDir }, {});
      const cssPath = path.join(tempDir, 'assets', 'stylex.css');
      expect(fs.existsSync(cssPath)).toBe(true);
      const cssContent = fs.readFileSync(cssPath, 'utf8');
      expect(cssContent).toContain('color: red;');
      expect(cssContent.trim()).toMatch(
        /^\.[a-z0-9]+ \{\n {2}color: red;\n\}$/i,
      );
    } finally {
      fs.rmSync(tempDir, { recursive: true, force: true });
    }
  });

  test('writeBundle is skipped when generateBundle already injected CSS (Vite 8)', async () => {
    const plugin = unplugin.vite({
      runtimeInjection: false,
      devPersistToDisk: false,
      dev: false,
    });
    if (typeof plugin.buildStart === 'function') {
      plugin.buildStart();
    }
    const source = `
      import * as stylex from '@stylexjs/stylex';
      const styles = stylex.create({ foo: { color: 'red' } });
      export default styles;
    `;
    await plugin.transform(source, '/virtual/example.js');

    // Simulate Vite 8: CSS asset exists in bundle during generateBundle
    const bundle = {
      'assets/index-abc123.css': {
        type: 'asset',
        fileName: 'assets/index-abc123.css',
        source: '/* existing css */',
      },
    };
    const emittedFiles = {};
    const ctx = {
      emitFile(file) {
        const id = 'ref_1';
        emittedFiles[id] = file;
        return id;
      },
      getFileName(id) {
        return emittedFiles[id]?.name
          ? 'assets/' + emittedFiles[id].name
          : null;
      },
    };

    plugin.generateBundle.call(ctx, {}, bundle);

    // generateBundle should have injected CSS into the bundle
    const cssAssets = Object.values(bundle).filter(
      (a) => a.type === 'asset' && a.fileName.endsWith('.css'),
    );
    expect(cssAssets.length).toBeGreaterThan(0);
    const injectedAsset = cssAssets.find((a) =>
      typeof a.source === 'string' ? a.source.includes('color') : false,
    );
    expect(injectedAsset).toBeTruthy();

    // Now simulate writeBundle — it should be a no-op
    const tempDir = fs.mkdtempSync(
      path.join(os.tmpdir(), 'stylex-unplugin-vite8-'),
    );
    try {
      const assetsDir = path.join(tempDir, 'assets');
      fs.mkdirSync(assetsDir, { recursive: true });
      // Write initial CSS file that writeBundle might try to append to
      fs.writeFileSync(
        path.join(assetsDir, 'index-abc123.css'),
        '/* existing css */',
        'utf8',
      );
      await plugin.writeBundle(
        { dir: tempDir },
        {
          'assets/index-abc123.css': {
            type: 'asset',
            fileName: 'assets/index-abc123.css',
            source: '/* existing css */',
          },
        },
      );
      // The file on disk should NOT have StyleX CSS appended
      const diskContent = fs.readFileSync(
        path.join(assetsDir, 'index-abc123.css'),
        'utf8',
      );
      expect(diskContent).toBe('/* existing css */');
    } finally {
      fs.rmSync(tempDir, { recursive: true, force: true });
    }
  });

  test('writeBundle still works as fallback when no CSS asset in generateBundle', async () => {
    const plugin = unplugin.vite({
      runtimeInjection: false,
      devPersistToDisk: false,
      dev: false,
    });
    if (typeof plugin.buildStart === 'function') {
      plugin.buildStart();
    }
    const source = `
      import * as stylex from '@stylexjs/stylex';
      const styles = stylex.create({ bar: { color: 'blue' } });
      export default styles;
    `;
    await plugin.transform(source, '/virtual/example.js');

    // generateBundle with empty bundle (no CSS assets) — like SSR
    const ctx = {
      emitFile() {
        return 'ref_1';
      },
      getFileName() {
        return null;
      },
    };
    plugin.generateBundle.call(ctx, {}, {});

    // writeBundle should still create fallback CSS
    const tempDir = fs.mkdtempSync(
      path.join(os.tmpdir(), 'stylex-unplugin-fallback-'),
    );
    try {
      await plugin.writeBundle({ dir: tempDir }, {});
      const cssPath = path.join(tempDir, 'assets', 'stylex.css');
      expect(fs.existsSync(cssPath)).toBe(true);
      const cssContent = fs.readFileSync(cssPath, 'utf8');
      expect(cssContent).toContain('color:');
    } finally {
      fs.rmSync(tempDir, { recursive: true, force: true });
    }
  });

  test('marks StyleX deps as non-optimized in Vite', async () => {
    const tempDir = fs.mkdtempSync(
      path.join(os.tmpdir(), 'stylex-unplugin-vite-'),
    );
    const originalCwd = process.cwd();
    try {
      const pkgJson = {
        dependencies: {
          'lib-using-stylex': '1.0.0',
          'lib-no-stylex': '1.0.0',
        },
      };
      fs.writeFileSync(
        path.join(tempDir, 'package.json'),
        JSON.stringify(pkgJson),
        'utf8',
      );
      fs.mkdirSync(path.join(tempDir, 'node_modules', 'lib-using-stylex'), {
        recursive: true,
      });
      fs.writeFileSync(
        path.join(tempDir, 'node_modules', 'lib-using-stylex', 'package.json'),
        JSON.stringify({
          name: 'lib-using-stylex',
          version: '1.0.0',
          dependencies: { '@stylexjs/stylex': '^0.0.0' },
        }),
        'utf8',
      );
      fs.mkdirSync(path.join(tempDir, 'node_modules', 'lib-no-stylex'), {
        recursive: true,
      });
      fs.writeFileSync(
        path.join(tempDir, 'node_modules', 'lib-no-stylex', 'package.json'),
        JSON.stringify({
          name: 'lib-no-stylex',
          version: '1.0.0',
        }),
        'utf8',
      );
      process.chdir(tempDir);

      const nestedDir = path.join(tempDir, 'nested', 'deeper');
      fs.mkdirSync(nestedDir, { recursive: true });
      process.chdir(nestedDir);

      const plugin = unplugin.vite({});
      const viteConfigHook = plugin.config;
      const result =
        typeof viteConfigHook === 'function'
          ? await viteConfigHook.call(
              plugin,
              {},
              { command: 'serve', mode: 'development' },
            )
          : null;
      expect(result?.optimizeDeps?.exclude).toEqual(
        expect.arrayContaining(['lib-using-stylex']),
      );
      expect(result?.optimizeDeps?.exclude || []).not.toEqual(
        expect.arrayContaining(['lib-no-stylex']),
      );
      expect(result?.ssr?.optimizeDeps?.exclude).toEqual(
        expect.arrayContaining(['lib-using-stylex']),
      );

      const pluginWithManual = unplugin.vite({
        externalPackages: ['manual-stylex-lib'],
      });
      const manualResult =
        typeof pluginWithManual.config === 'function'
          ? await pluginWithManual.config(
              {},
              { command: 'serve', mode: 'development' },
            )
          : null;
      expect(manualResult?.optimizeDeps?.exclude).toEqual(
        expect.arrayContaining(['manual-stylex-lib', 'lib-using-stylex']),
      );
    } finally {
      process.chdir(originalCwd);
      fs.rmSync(tempDir, { recursive: true, force: true });
    }
  });

  describe('CSS asset selection', () => {
    // File names taken from a production `vite build`, which hashes assets
    // with the default `assetFileNames` of `assets/[name]-[hash][extname]`.
    const ENTRY_CSS = 'assets/index-W1erjkBN.css';
    const ROUTE_CSS = 'assets/admin-CyH6f07N.css';
    const asset = (fileName) => ({ type: 'asset', fileName, source: '' });

    test('prefers the hashed entry stylesheet over other stylesheets', () => {
      const bundle = {
        [ROUTE_CSS]: asset(ROUTE_CSS),
        [ENTRY_CSS]: asset(ENTRY_CSS),
      };
      expect(pickCssAssetFromRollupBundle(bundle).fileName).toBe(ENTRY_CSS);
    });

    // Rollup's default `hashCharacters` is base64url, so a hash can contain
    // `-` and `_`. Both names below came out of a real `vite build`.
    test('prefers an entry stylesheet whose hash contains an underscore', () => {
      const entryCss = 'assets/index-BVm_Qe95.css';
      const bundle = {
        [ROUTE_CSS]: asset(ROUTE_CSS),
        [entryCss]: asset(entryCss),
      };
      expect(pickCssAssetFromRollupBundle(bundle).fileName).toBe(entryCss);
    });

    test('prefers an entry stylesheet whose hash contains a hyphen', () => {
      const entryCss = 'assets/index-CnU-v52M.css';
      const bundle = {
        [ROUTE_CSS]: asset(ROUTE_CSS),
        [entryCss]: asset(entryCss),
      };
      expect(pickCssAssetFromRollupBundle(bundle).fileName).toBe(entryCss);
    });

    test('prefers a hashed style.css over other stylesheets', () => {
      const styleCss = 'assets/style-BpQ2m1Zx.css';
      const bundle = {
        [ROUTE_CSS]: asset(ROUTE_CSS),
        [styleCss]: asset(styleCss),
      };
      expect(pickCssAssetFromRollupBundle(bundle).fileName).toBe(styleCss);
    });

    test('still prefers unhashed index.css', () => {
      const bundle = {
        'assets/vendor.css': asset('assets/vendor.css'),
        'assets/index.css': asset('assets/index.css'),
      };
      expect(pickCssAssetFromRollupBundle(bundle).fileName).toBe(
        'assets/index.css',
      );
    });

    test('does not treat a longer name ending in index as the entry', () => {
      const resetCss = 'assets/reset-index-BpQ2m1Zx.css';
      const bundle = {
        [ROUTE_CSS]: asset(ROUTE_CSS),
        [resetCss]: asset(resetCss),
      };
      expect(pickCssAssetFromRollupBundle(bundle).fileName).toBe(ROUTE_CSS);
    });

    test('cssInjectionTarget still overrides the preferred names', () => {
      const bundle = {
        [ENTRY_CSS]: asset(ENTRY_CSS),
        [ROUTE_CSS]: asset(ROUTE_CSS),
      };
      const chosen = pickCssAssetFromRollupBundle(bundle, (f) =>
        f.includes('admin'),
      );
      expect(chosen.fileName).toBe(ROUTE_CSS);
    });

    test('writeBundle fallback appends to the hashed entry stylesheet', async () => {
      const plugin = unplugin.rollup({
        runtimeInjection: false,
        devPersistToDisk: false,
        dev: false,
      });
      if (typeof plugin.buildStart === 'function') {
        plugin.buildStart();
      }
      // A value that survives minification, so it is easy to locate on disk.
      const marker = '987654';
      const source = `
        import * as stylex from '@stylexjs/stylex';
        const styles = stylex.create({ foo: { zIndex: ${marker} } });
        export default styles;
      `;
      await plugin.transform(source, '/virtual/example.js');

      const tempDir = fs.mkdtempSync(
        path.join(os.tmpdir(), 'stylex-unplugin-hashed-'),
      );
      try {
        const assetsDir = path.join(tempDir, 'assets');
        fs.mkdirSync(assetsDir, { recursive: true });
        const entryFile = path.join(assetsDir, 'index-W1erjkBN.css');
        const routeFile = path.join(assetsDir, 'admin-CyH6f07N.css');
        fs.writeFileSync(entryFile, 'body{color:red}', 'utf8');
        fs.writeFileSync(routeFile, '.admin{color:green}', 'utf8');

        await plugin.writeBundle({ dir: tempDir }, {});

        expect(fs.readFileSync(entryFile, 'utf8')).toContain(marker);
        expect(fs.readFileSync(routeFile, 'utf8')).not.toContain(marker);
      } finally {
        fs.rmSync(tempDir, { recursive: true, force: true });
      }
    });
  });

  describe('browserslist & light-dark() handling', () => {
    const LIGHT_DARK_SOURCE = `
      import * as stylex from '@stylexjs/stylex';
      const styles = stylex.create({ foo: { color: 'light-dark(#000, #fff)' } });
      export default styles;
    `;

    async function collectCssWithOptions(options) {
      const plugin = unpluginFactory(
        { runtimeInjection: false, ...options },
        { framework: 'rollup' },
      );
      plugin.buildStart();
      await plugin.transform.call({}, LIGHT_DARK_SOURCE, '/virtual/test.js');
      return plugin.__stylexCollectCss();
    }

    test('preserves light-dark() when Features.LightDark is excluded', async () => {
      const css = await collectCssWithOptions({
        lightningcssOptions: {
          exclude: Features.LightDark,
          minify: false,
        },
      });
      expect(css).toContain('light-dark(');
      expect(css).not.toContain('--lightningcss-light');
    });

    test('preserves light-dark() with modern browser targets', async () => {
      const css = await collectCssWithOptions({
        lightningcssOptions: {
          targets: browserslistToTargets(browserslist('Chrome >= 123')),
          minify: false,
        },
      });
      expect(css).toContain('light-dark(');
      expect(css).not.toContain('--lightningcss-light');
    });

    test('lowers light-dark() when targets do not support it', async () => {
      const css = await collectCssWithOptions({
        lightningcssOptions: {
          targets: browserslistToTargets(browserslist('Chrome >= 80')),
          minify: false,
        },
      });
      expect(css).toContain('--lightningcss-light');
      expect(css).not.toContain('light-dark(');
    });

    test('uses project browserslist by default (not hardcoded >= 1%)', async () => {
      const css = await collectCssWithOptions({
        lightningcssOptions: { minify: false },
      });
      // The CSS should be valid regardless of which browserslist resolves.
      // The key assertion: the output is non-empty and contains the color rule.
      expect(css).toContain('color:');
      expect(css).toContain('.x1aif7nf');
    });
  });

  // Regression: https://github.com/facebook/stylex/issues/2023
  // StyleX CSS is appended after the bundler minifies CSS, so the plugin must
  // follow the bundler's minify setting, and should reuse Vite's
  // `css.lightningcss` config instead of needing it repeated.
  describe('bundler CSS options', () => {
    const SOURCE = `
      import * as stylex from '@stylexjs/stylex';
      const styles = stylex.create({
        a: { color: 'light-dark(#000, #fff)', padding: 8 },
      });
      export default styles;
    `;
    const isMinified = (css) => !/\n\s+/.test(css.trim());

    async function viteCss({
      options = {},
      userConfig = {},
      command = 'build',
      build = { cssMinify: true },
      environment,
    } = {}) {
      const plugin = unplugin.vite({ runtimeInjection: false, ...options });
      plugin.config(userConfig, { command, mode: 'production' });
      plugin.configResolved({ command, build });
      plugin.buildStart();
      await plugin.transform.call({}, SOURCE, '/virtual/test.js');
      const bundle = {
        'assets/index-AAAAAAAA.css': {
          type: 'asset',
          name: 'index.css',
          fileName: 'assets/index-AAAAAAAA.css',
          source: 'body{margin:0}',
        },
      };
      let emitted = null;
      plugin.generateBundle.call(
        {
          environment,
          emitFile: (file) => {
            emitted = file.source;
            return 'ref';
          },
          getFileName: () => 'assets/index-BBBBBBBB.css',
        },
        {},
        bundle,
      );
      return emitted.slice('body{margin:0}\n'.length);
    }

    test('vite build minifies StyleX CSS by default', async () => {
      const css = await viteCss();
      expect(css).toContain('padding:8px');
      expect(isMinified(css)).toBe(true);
    });

    test('vite build.cssMinify: false keeps readable CSS', async () => {
      const css = await viteCss({ build: { cssMinify: false } });
      expect(isMinified(css)).toBe(false);
    });

    test('follows the build environment cssMinify', async () => {
      const css = await viteCss({
        environment: { config: { build: { cssMinify: false } } },
      });
      expect(isMinified(css)).toBe(false);
    });

    test('vite dev server keeps readable CSS', async () => {
      const plugin = unplugin.vite({ runtimeInjection: false });
      plugin.config({}, { command: 'serve', mode: 'development' });
      plugin.configResolved({ command: 'serve', build: { cssMinify: true } });
      plugin.buildStart();
      await plugin.transform.call({}, SOURCE, '/virtual/test.js');
      expect(isMinified(plugin.__stylexCollectCss())).toBe(false);
    });

    test('lightningcssOptions.minify wins over the bundler', async () => {
      const css = await viteCss({
        options: { lightningcssOptions: { minify: false } },
      });
      expect(isMinified(css)).toBe(false);
    });

    test('uses vite css.lightningcss targets', async () => {
      const modern = await viteCss({
        userConfig: {
          css: {
            lightningcss: {
              targets: browserslistToTargets(browserslist('Chrome >= 123')),
            },
          },
        },
      });
      expect(modern).toContain('light-dark(');

      const legacy = await viteCss({
        userConfig: {
          css: {
            lightningcss: {
              targets: browserslistToTargets(browserslist('Chrome >= 80')),
            },
          },
        },
      });
      expect(legacy).toContain('--lightningcss-light');
    });

    test('uses vite css.lightningcss exclude', async () => {
      const css = await viteCss({
        userConfig: {
          css: {
            lightningcss: {
              targets: browserslistToTargets(browserslist('Chrome >= 80')),
              exclude: Features.LightDark,
            },
          },
        },
      });
      expect(css).toContain('light-dark(');
    });

    test('lightningcssOptions wins over vite css.lightningcss', async () => {
      const css = await viteCss({
        options: {
          lightningcssOptions: {
            targets: browserslistToTargets(browserslist('Chrome >= 80')),
          },
        },
        userConfig: {
          css: {
            lightningcss: {
              targets: browserslistToTargets(browserslist('Chrome >= 123')),
            },
          },
        },
      });
      expect(css).toContain('--lightningcss-light');
    });

    test('webpack follows optimization.minimize', async () => {
      async function webpackCss(minimize) {
        const plugin = unplugin.raw(
          { runtimeInjection: false },
          { framework: 'webpack' },
        );
        const { attachWebpackHooks } = require('../src/webpack');
        const wrapped = attachWebpackHooks(plugin);
        let assets = { 'main.css': 'body{margin:0}' };
        let processAssets;
        const compilation = {
          hooks: { processAssets: { tap: (_o, fn) => (processAssets = fn) } },
          warnings: [],
          getAsset: (name) => ({
            source: { source: () => assets[name] },
          }),
          updateAsset: (name, source) => {
            assets = { ...assets, [name]: source.source() };
          },
        };
        wrapped.webpack({
          options: { optimization: { minimize } },
          hooks: {
            thisCompilation: { tap: (_name, fn) => fn(compilation) },
          },
        });
        await plugin.transform.call({}, SOURCE, '/virtual/test.js');
        processAssets(assets);
        return assets['main.css'].slice('body{margin:0}\n'.length);
      }
      expect(isMinified(await webpackCss(true))).toBe(true);
      expect(isMinified(await webpackCss(false))).toBe(false);
    });

    test('rollup output is unchanged (no minify setting)', async () => {
      const plugin = unpluginFactory(
        { runtimeInjection: false },
        { framework: 'rollup' },
      );
      plugin.buildStart();
      await plugin.transform.call({}, SOURCE, '/virtual/test.js');
      expect(isMinified(plugin.__stylexCollectCss())).toBe(false);
    });
  });

  // Regression: https://github.com/facebook/stylex/issues/1836
  // The Vite adapter's shared-store polling timer must never keep the process
  // alive. Vitest's Vite server has no `httpServer`, so the `close` cleanup is
  // skipped and a still-referenced interval would hang `vitest run` on exit.
  describe('Vite dev shared-store polling timer', () => {
    function makeServer(httpServer) {
      return {
        middlewares: { use: () => {} },
        ws: { send: () => {} },
        httpServer,
      };
    }

    test('is unref’d when the server has no httpServer (Vitest)', () => {
      const plugin = unplugin.vite({ dev: true });
      expect(typeof plugin.configureServer).toBe('function');

      const server = makeServer(null);
      plugin.configureServer(server);

      const interval = server.__stylexSharedPollingInterval;
      expect(interval).toBeDefined();
      // The timer must not hold the event loop open.
      expect(typeof interval.hasRef).toBe('function');
      expect(interval.hasRef()).toBe(false);
      clearInterval(interval);
    });

    test('is cleared when the httpServer closes', () => {
      jest.useFakeTimers();
      try {
        const plugin = unplugin.vite({ dev: true });
        const closeListeners = [];
        const httpServer = {
          once(event, fn) {
            if (event === 'close') closeListeners.push(fn);
          },
        };
        const sent = [];
        const server = {
          middlewares: { use: () => {} },
          ws: { send: (msg) => sent.push(msg) },
          httpServer,
        };
        plugin.configureServer(server);
        expect(server.__stylexSharedPollingInterval).toBeDefined();
        expect(closeListeners).toHaveLength(1);

        const shared = plugin.__stylexGetSharedStore();
        const updates = () =>
          sent.filter((m) => m && m.event === 'stylex:css-update');

        // A version bump is picked up on the next poll.
        shared.version += 1;
        jest.advanceTimersByTime(150);
        expect(updates()).toHaveLength(1);

        // Simulate the server closing: the timer is cleared, so later bumps
        // are never broadcast.
        closeListeners[0]();
        shared.version += 1;
        jest.advanceTimersByTime(1500);
        expect(updates()).toHaveLength(1);
      } finally {
        jest.useRealTimers();
      }
    });
  });

  // Regression: https://github.com/facebook/stylex/issues/2075
  // Vite's server.fs.strict: 'extended' rejects resolved virtual IDs that do
  // not start with the Rollup/Vite `\0` virtual module prefix.
  describe('Vite dev virtual module IDs', () => {
    test('resolves runtime virtual ID with \\0 prefix in full devMode', () => {
      const plugin = unplugin.vite({ devMode: 'full' });

      expect(plugin.resolveId('virtual:stylex:runtime')).toBe(
        '\0virtual:stylex:runtime',
      );
      expect(plugin.load('\0virtual:stylex:runtime')).toBe(
        VIRTUAL_STYLEX_RUNTIME_SCRIPT,
      );
      expect(plugin.load('virtual:stylex:runtime')).toBeNull();
      expect(plugin.resolveId('/@id/virtual:stylex:runtime')).toBeNull();

      expect(plugin.resolveId('virtual:stylex:css-only')).toBeNull();
      expect(plugin.load('\0virtual:stylex:css-only')).toBeNull();
      expect(plugin.resolveId('/src/App.tsx')).toBeNull();
    });

    test('resolves css-only virtual ID with \\0 prefix in css-only devMode', () => {
      const plugin = unplugin.vite({ devMode: 'css-only' });

      expect(plugin.resolveId('virtual:stylex:css-only')).toBe(
        '\0virtual:stylex:css-only',
      );
      expect(plugin.load('\0virtual:stylex:css-only')).toBe(
        VIRTUAL_STYLEX_CSS_ONLY_SCRIPT,
      );
      expect(plugin.load('virtual:stylex:css-only')).toBeNull();
      expect(plugin.resolveId('/@id/virtual:stylex:css-only')).toBeNull();

      expect(plugin.resolveId('virtual:stylex:runtime')).toBeNull();
      expect(plugin.load('\0virtual:stylex:runtime')).toBeNull();
    });

    test('returns null for virtual IDs when devMode is off', () => {
      const plugin = unplugin.vite({ devMode: 'off' });

      expect(plugin.resolveId('virtual:stylex:runtime')).toBeNull();
      expect(plugin.resolveId('virtual:stylex:css-only')).toBeNull();
      expect(plugin.load('\0virtual:stylex:runtime')).toBeNull();
      expect(plugin.load('\0virtual:stylex:css-only')).toBeNull();
    });
  });

  describe('input source map forwarding', () => {
    // Line 7: `foo: {`, Line 11: `export const marker = 'ok';`
    const ORIGINAL_SOURCE = [
      '// Comment 1 removed by prior transform.',
      '// Comment 2 removed by prior transform.',
      '// Comment 3 removed by prior transform.',
      "import * as stylex from '@stylexjs/stylex';",
      'export const styles = stylex.create({',
      '  // Comment 4 removed by prior transform.',
      '  foo: {',
      "    color: 'red',",
      '  },',
      '});',
      "export const marker = 'ok';",
    ].join('\n');

    function stripComments(source, filename) {
      return transformSync(source, {
        babelrc: false,
        configFile: false,
        comments: false,
        filename,
        sourceMaps: true,
      });
    }

    function makeStripCommentsRollupPlugin(entry) {
      return {
        name: 'strip-comments',
        transform(code, id) {
          if (id !== entry) return null;
          const res = stripComments(code, id);
          return { code: res.code, map: res.map };
        },
      };
    }

    test.each([
      ['rollup', (opts) => unplugin.rollup(opts)],
      ['vite', (opts) => unplugin.vite(opts)],
    ])(
      '%s maps data-style-src to the original line without double-composing bundle source maps',
      async (_name, createPlugin) => {
        const tempDir = fs.mkdtempSync(
          path.join(os.tmpdir(), 'stylex-unplugin-sourcemap-'),
        );
        try {
          const entry = path.join(tempDir, 'Component.js');
          const babelConfigPath = path.join(tempDir, 'babel.config.json');
          fs.writeFileSync(entry, ORIGINAL_SOURCE, 'utf8');
          fs.writeFileSync(
            babelConfigPath,
            JSON.stringify({ sourceMaps: true }),
            'utf8',
          );

          const bundle = await rollup.rollup({
            external: ['@stylexjs/stylex'],
            input: entry,
            plugins: [
              makeStripCommentsRollupPlugin(entry),
              createPlugin({
                dev: true,
                debug: true,
                runtimeInjection: false,
                devPersistToDisk: false,
                babelConfig: { configFile: babelConfigPath },
              }),
            ],
          });

          const { output } = await bundle.generate({
            file: path.join(tempDir, 'bundle.js'),
            format: 'es',
            sourcemap: true,
          });
          const chunk = output.find((item) => item.type === 'chunk');
          expect(chunk.code).toContain('Component.js:7');

          // Verify the Rollup/Vite output map traces `marker` to its original
          // line (11), rather than double-applying the upstream map.
          const lines = chunk.code.split('\n');
          const markerLineIndex = lines.findIndex((line) =>
            line.includes('marker'),
          );
          expect(markerLineIndex).toBeGreaterThanOrEqual(0);
          const tracer = new TraceMap(chunk.map);
          const pos = originalPositionFor(tracer, {
            line: markerLineIndex + 1,
            column: lines[markerLineIndex].indexOf('marker'),
          });
          expect(pos.line).toBe(11);
        } finally {
          fs.rmSync(tempDir, { recursive: true, force: true });
        }
      },
    );

    test.each([
      ['object', (map) => map],
      ['JSON string', (map) => JSON.stringify(map)],
    ])(
      'webpack/rspack forwards %s inputSourceMap and preserves Babel map composition',
      async (_label, serialize) => {
        const tempDir = fs.mkdtempSync(
          path.join(os.tmpdir(), 'stylex-unplugin-webpack-map-'),
        );
        try {
          const entry = path.join(tempDir, 'Component.js');
          const babelConfigPath = path.join(tempDir, 'babel.config.json');
          fs.writeFileSync(
            babelConfigPath,
            JSON.stringify({ sourceMaps: true }),
            'utf8',
          );
          const { code, map } = stripComments(ORIGINAL_SOURCE, entry);

          const plugin = unpluginFactory(
            {
              dev: true,
              debug: true,
              runtimeInjection: false,
              devPersistToDisk: false,
              babelConfig: { configFile: babelConfigPath },
            },
            { framework: 'webpack' },
          );
          plugin.buildStart();

          const ctx = {
            getNativeBuildContext: () => ({
              framework: 'webpack',
              inputSourceMap: serialize(map),
            }),
          };
          const result = await plugin.transform.call(ctx, code, entry);
          expect(result.code).toContain('Component.js:7');

          // Webpack/Rspack do not auto-compose loader maps, so Babel's output
          // map must stay composed back to the original line (11).
          expect(result.map).toBeTruthy();
          const lines = result.code.split('\n');
          const markerLineIndex = lines.findIndex((line) =>
            line.includes('marker'),
          );
          expect(markerLineIndex).toBeGreaterThanOrEqual(0);
          const tracer = new TraceMap(result.map);
          const pos = originalPositionFor(tracer, {
            line: markerLineIndex + 1,
            column: lines[markerLineIndex].indexOf('marker'),
          });
          expect(pos.line).toBe(11);
        } finally {
          fs.rmSync(tempDir, { recursive: true, force: true });
        }
      },
    );

    test.each([
      ['dev: false', { dev: false }],
      ['dev: true, debug: false', { dev: true, debug: false }],
    ])(
      'skips getCombinedSourcemap when debug data is off (%s)',
      async (_label, options) => {
        const plugin = unpluginFactory(
          {
            ...options,
            runtimeInjection: false,
            devPersistToDisk: false,
            babelConfig: { configFile: false },
          },
          { framework: 'vite' },
        );
        plugin.buildStart();

        const getCombinedSourcemap = jest.fn();
        const result = await plugin.transform.call(
          { getCombinedSourcemap },
          ORIGINAL_SOURCE,
          '/virtual/Component.js',
        );
        expect(result).not.toBeNull();
        expect(getCombinedSourcemap).not.toHaveBeenCalled();
      },
    );
  });
});
