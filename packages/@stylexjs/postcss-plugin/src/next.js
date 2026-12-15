/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

const fs = require('node:fs');
const path = require('node:path');
const url = require('node:url');
const {
  DEFAULT_IMPORT_SOURCES,
  discoverStylexPackageDirectories,
} = require('./discovery');

const ASYNC_CONFIG_ERRORS = ['ERR_REQUIRE_ASYNC_MODULE', 'ERR_REQUIRE_ESM'];
const PLUGIN_NAME = '@stylexjs/postcss-plugin';
// Next's names, in Next's order.
const CONFIG_FILES = [
  '.postcssrc.json',
  'postcss.config.json',
  '.postcssrc.js',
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

// The packages in node_modules that the loader still compiles: StyleX
// dependencies found the way the PostCSS plugin finds them, and
// transpilePackages. They can ship StyleX source.
function stylexPackages(nextConfig, options) {
  const names = discoverStylexPackageDirectories({
    cwd: options.cwd ?? process.cwd(),
    importSources: options.importSources ?? DEFAULT_IMPORT_SOURCES,
  }).map(
    (dir) =>
      JSON.parse(fs.readFileSync(path.join(dir, 'package.json'), 'utf8')).name,
  );
  return [...new Set([...(nextConfig.transpilePackages ?? []), ...names])];
}

// Matches files in those packages.
function packagesPathOf(packages) {
  if (packages.length === 0) return null;
  const pattern = packages
    .map((name) =>
      name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&').replace('/', '[\\\\/]'),
    )
    .join('|');
  return new RegExp(`(?:^|[\\\\/])node_modules[\\\\/](?:${pattern})[\\\\/]`);
}

// Drops undefined values (an unset `process.env` variable, say), which mean
// the same as a missing key. Turbopack rejects loader options that JSON
// changes.
function withoutUndefined(value) {
  if (Array.isArray(value)) return value.map(withoutUndefined);
  if (value == null || Object.getPrototypeOf(value) !== Object.prototype) {
    return value;
  }
  return Object.fromEntries(
    Object.entries(value)
      .filter(([, item]) => item !== undefined)
      .map(([key, item]) => [key, withoutUndefined(item)]),
  );
}

// The project's Next version as [major, minor], or null when Next is not
// found (then the latest format is used). Next loads next.config from the
// project directory, the working directory, which can have another Next than
// the StyleX `cwd` (a workspace root, say).
function nextVersion() {
  try {
    const file = require.resolve('next/package.json', {
      paths: [process.cwd()],
    });
    const { version } = JSON.parse(fs.readFileSync(file, 'utf8'));
    return version.split('.').slice(0, 2).map(Number);
  } catch {
    return null;
  }
}

// Adds a loader to a Next 15 rule: a list of loaders, `{ loaders, as }`, or a
// map from built-in conditions to rules, where `false` stays off. The loader
// goes last, so it runs first, as `enforce: 'pre'` does for webpack.
function withLoader15(rule, loader) {
  const loaders = loader == null ? [] : [loader];
  if (Array.isArray(rule)) return { loaders: [...rule, ...loaders] };
  if (Array.isArray(rule?.loaders)) {
    return { ...rule, loaders: [...rule.loaders, ...loaders] };
  }
  if (rule === null || typeof rule !== 'object') return rule;
  return Object.fromEntries(
    Object.entries(rule).map(([key, item]) => [
      key,
      withLoader15(item, loader),
    ]),
  );
}

let warnedRule = false;

function addLoader(nextConfig, options) {
  const loader = (dev) => ({
    loader: require.resolve('./loader'),
    options: { dev, ...withoutUndefined(options) },
  });
  const packages = stylexPackages(nextConfig, options);
  const packagesPath = packagesPathOf(packages);
  // Next throws when a package is both transpiled and external on the server
  // (Next 14 names the list experimental.serverComponentsExternalPackages).
  const external = new Set([
    ...(nextConfig.serverExternalPackages ?? []),
    ...(nextConfig.experimental?.serverComponentsExternalPackages ?? []),
  ]);
  const transpilePackages = packages.filter(
    (name) =>
      !external.has(name) || nextConfig.transpilePackages?.includes(name),
  );
  const rules = nextConfig.turbopack?.rules ?? {};
  const glob = '*.{js,jsx,mjs,cjs,ts,tsx,mts,cts}';
  const [major, minor] = nextVersion() ?? [Infinity];
  let turbopack;
  if (major >= 16) {
    turbopack = {
      ...nextConfig.turbopack,
      rules: {
        ...rules,
        [glob]: [
          ...[true, false].map((dev) => ({
            condition: {
              all: [
                packagesPath == null
                  ? { not: 'foreign' }
                  : { any: [{ not: 'foreign' }, { path: packagesPath }] },
                dev ? 'development' : 'production',
              ],
            },
            loaders: [loader(dev)],
          })),
          ...[].concat(rules[glob] ?? []),
        ],
      },
    };
  } else if (major === 15 && minor >= 3) {
    // Next 15 takes one rule per glob: a map from built-in conditions to
    // rules, without path conditions. With StyleX dependencies the loader
    // runs on node_modules too, where it skips the files that do not import
    // StyleX. A rule the user has for the glob gets the loader added.
    const rule = rules[glob] ?? [];
    if (Array.isArray(rule) || (rule !== null && typeof rule === 'object')) {
      turbopack = {
        ...nextConfig.turbopack,
        rules: {
          ...rules,
          [glob]: {
            ...(packagesPath == null && {
              foreign: rules[glob] != null && withLoader15(rule),
            }),
            development: withLoader15(rule, loader(true)),
            production: withLoader15(rule, loader(false)),
          },
        },
      };
    } else if (!warnedRule) {
      warnedRule = true;
      console.warn(
        `withStylex cannot add the StyleX loader to your Turbopack rule for "${glob}", so Turbopack builds skip StyleX. Give that rule a list of loaders or { loaders }.`,
      );
    }
  }
  // Before Next 15.3 there is no `turbopack` key, and Turbopack builds get no
  // StyleX loader.
  return {
    ...nextConfig,
    // Next bundles these on the server too, so the loader compiles them there.
    // Otherwise the Pages Router loads them from node_modules as they are.
    ...(transpilePackages.length > 0 && { transpilePackages }),
    webpack(config, context) {
      config.module.rules.push({
        test: /\.[cm]?[jt]sx?$/,
        exclude:
          packagesPath == null
            ? /node_modules/
            : { and: [/node_modules/], not: [packagesPath] },
        enforce: 'pre',
        use: [loader(context.dev)],
      });
      return nextConfig.webpack ? nextConfig.webpack(config, context) : config;
    },
    ...(turbopack != null && { turbopack }),
  };
}

module.exports = { withStylex };
