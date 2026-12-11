/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

const fs = require('node:fs');
const path = require('node:path');

const PLUGIN_NAME = '@stylexjs/postcss-plugin';
const CONFIG_FILES = [
  'postcss.config.json',
  'postcss.config.js',
  'postcss.config.mjs',
  'postcss.config.cjs',
];

// Finds the PostCSS config the way Next does: the nearest package.json
// `postcss` key, else the nearest postcss.config file.
function readPostcssConfig(cwd) {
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
    if (postcss != null && typeof postcss === 'object') return postcss;
  }
  for (const dir of dirs) {
    for (const name of CONFIG_FILES) {
      const file = path.join(dir, name);
      if (!fs.existsSync(file)) continue;
      if (name.endsWith('.json'))
        return JSON.parse(fs.readFileSync(file, 'utf8'));
      const config = require(file);
      return config?.plugins != null ? config : config?.default;
    }
  }
  return null;
}

// The options of the StyleX entry in the project's PostCSS config.
function readStylexOptions(cwd) {
  const plugins = readPostcssConfig(cwd)?.plugins;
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
  const options = stylexOptions ?? readStylexOptions(process.cwd());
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
