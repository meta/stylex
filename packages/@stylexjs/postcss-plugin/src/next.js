/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

const fs = require('node:fs');
const path = require('node:path');
const url = require('node:url');

const ASYNC_CONFIG_ERRORS = ['ERR_REQUIRE_ASYNC_MODULE', 'ERR_REQUIRE_ESM'];
const PLUGIN_NAME = '@stylexjs/postcss-plugin';
const CONFIG_FILES = [
  'postcss.config.json',
  'postcss.config.js',
  'postcss.config.mjs',
  'postcss.config.cjs',
];

// Finds the PostCSS config the way Next does: the nearest package.json
// `postcss` key, else the nearest postcss.config file. Returns the config, or
// the path of a JS config file to load.
function findPostcssConfig(cwd) {
  const dirs = [];
  for (let dir = path.resolve(cwd); ; dir = path.dirname(dir)) {
    dirs.push(dir);
    if (path.dirname(dir) === dir) break;
  }
  const pkg = dirs
    .map((dir) => path.join(dir, 'package.json'))
    .find((file) => fs.existsSync(file));
  if (pkg != null) {
    const { postcss } = JSON.parse(fs.readFileSync(pkg, 'utf8'));
    if (postcss != null && typeof postcss === 'object')
      return { config: postcss };
  }
  for (const dir of dirs) {
    for (const name of CONFIG_FILES) {
      const file = path.join(dir, name);
      if (!fs.existsSync(file)) continue;
      if (name.endsWith('.json'))
        return { config: JSON.parse(fs.readFileSync(file, 'utf8')) };
      return { file };
    }
  }
  return null;
}

const configOf = (module) =>
  module?.plugins != null ? module : module?.default;

// The options of the StyleX entry in the project's PostCSS config.
function stylexOptionsOf(config) {
  const plugins = config?.plugins;
  const entry = Array.isArray(plugins)
    ? plugins.find((p) => p === PLUGIN_NAME || p?.[0] === PLUGIN_NAME)
    : plugins?.[PLUGIN_NAME] && [PLUGIN_NAME, plugins[PLUGIN_NAME]];
  const options = Array.isArray(entry) ? entry[1] : undefined;
  if (options?.compiler == null) {
    throw new Error(
      `withStylex reads the StyleX options from the "${PLUGIN_NAME}" entry of your PostCSS config. Add one with compiler: 'babel' or 'rust'.`,
    );
  }
  return options;
}

// Adds the StyleX loader to a Next config, for webpack and Turbopack. The
// options default to the PostCSS plugin's, so the JS and CSS match.
function withStylex(nextConfig = {}, stylexOptions) {
  let options = stylexOptions;
  let importOptions = null;
  if (options == null) {
    const found = findPostcssConfig(process.cwd());
    try {
      options = stylexOptionsOf(
        found?.file != null ? configOf(require(found.file)) : found?.config,
      );
    } catch (error) {
      // An ESM config with top-level await, or any ESM config before Node
      // has require(esm). Next imports it, so do the same, in a config
      // function.
      if (!ASYNC_CONFIG_ERRORS.includes(error?.code)) throw error;
      importOptions = async () =>
        stylexOptionsOf(
          configOf(await import(url.pathToFileURL(found.file).href)),
        );
    }
  }
  if (importOptions == null && typeof nextConfig !== 'function') {
    return addLoader(nextConfig, options);
  }
  return async (...args) =>
    addLoader(
      typeof nextConfig === 'function' ? await nextConfig(...args) : nextConfig,
      options ?? (await importOptions()),
    );
}

function addLoader(nextConfig, options) {
  const loader = (dev) => ({
    loader: require.resolve('./loader'),
    options: { dev, ...options },
  });
  const rules = nextConfig.turbopack?.rules ?? {};
  const glob = '*.{js,jsx,mjs,cjs,ts,tsx,mts,cts}';
  return {
    ...nextConfig,
    webpack(config, context) {
      config.module.rules.push({
        test: /\.[cm]?[jt]sx?$/,
        exclude: /node_modules/,
        enforce: 'pre',
        use: [loader(context.dev)],
      });
      return nextConfig.webpack ? nextConfig.webpack(config, context) : config;
    },
    turbopack: {
      ...nextConfig.turbopack,
      rules: {
        ...rules,
        [glob]: [
          ...[true, false].map((dev) => ({
            condition: {
              all: [{ not: 'foreign' }, dev ? 'development' : 'production'],
            },
            loaders: [loader(dev)],
          })),
          ...[].concat(rules[glob] ?? []),
        ],
      },
    },
  };
}

module.exports = { withStylex };
