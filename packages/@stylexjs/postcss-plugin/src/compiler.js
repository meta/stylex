/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

const path = require('node:path');
const { createRequire } = require('node:module');
const babel = require('@babel/core');

// Options of the PostCSS plugin that are not StyleX options.
const PLUGIN_KEYS = [
  'compiler',
  'cwd',
  'babelConfig',
  'include',
  'exclude',
  'useCSSLayers',
];

// Babel options that ignore files by name.
const PATTERN_KEYS = ['only', 'ignore', 'test', 'include', 'exclude'];

// Compiles StyleX with the PostCSS plugin's options when `compiler` is set.
// The PostCSS plugin and the loader both use it, so the class names in the JS
// match the collected CSS.
module.exports = function createCompiler(pluginOptions) {
  const {
    compiler = 'babel',
    cwd = process.cwd(),
    babelConfig = {},
  } = pluginOptions;
  if (compiler !== 'babel' && compiler !== 'rust') {
    throw new TypeError(
      `@stylexjs/postcss-plugin: compiler must be 'babel' or 'rust', got ${JSON.stringify(compiler)}`,
    );
  }
  const { plugins = [], presets = [] } = babelConfig;
  const options = { ...pluginOptions };
  for (const key of PLUGIN_KEYS) delete options[key];
  options.dev ??= process.env.NODE_ENV === 'development';

  // @stylexjs/rust-plugin is an optional peer dependency, loaded from the
  // project on first use.
  const requireFromCwd = createRequire(path.join(cwd, 'package.json'));
  function loadRust(request) {
    try {
      return requireFromCwd(request);
    } catch (error) {
      if (
        error?.code === 'MODULE_NOT_FOUND' &&
        error.message.includes(request)
      ) {
        throw new Error(
          "@stylexjs/postcss-plugin: compiler: 'rust' needs @stylexjs/rust-plugin. Install it in your project.",
          { cause: error },
        );
      }
      throw error;
    }
  }

  // Whether Babel applies a project config (babel.config, .babelrc or a
  // package.json "babel" key) to the file, or ignores it. The answer depends on
  // the file's directory, so it is cached per directory, unless babelConfig
  // has file patterns of its own.
  const projectBabelConfigs = PATTERN_KEYS.some((key) => key in babelConfig)
    ? null
    : new Map();
  function hasProjectBabelConfig(filename, caller) {
    const dir = path.dirname(filename);
    let found = projectBabelConfigs?.get(dir);
    if (found == null) {
      const partial = babel.loadPartialConfig({
        cwd,
        ...babelConfig,
        filename,
        caller,
      });
      found = partial == null || partial.hasFilesystemConfig();
      projectBabelConfigs?.set(dir, found);
    }
    return found;
  }

  // Returns `{ code, map, metadata }`, or null for a file Babel ignores.
  function transform(filename, code, { inputSourceMap, sourceMaps } = {}) {
    if (typeof inputSourceMap === 'string') {
      inputSourceMap = JSON.parse(inputSourceMap);
    }
    // `.js` and `.jsx` files parse as Flow, `.ts`, `.mts` and `.cts` as
    // TypeScript without JSX (so `<T>value` is a type assertion), everything
    // else as TSX.
    const ext = path.extname(filename);
    const flow = /^\.jsx?$/.test(ext);
    const jsx = !/^\.[cm]?ts$/.test(ext);
    const caller = {
      name: '@stylexjs/postcss-plugin',
      platform: 'web',
      isDev: options.dev,
    };
    if (
      compiler === 'rust' &&
      plugins.length === 0 &&
      presets.length === 0 &&
      !hasProjectBabelConfig(filename, caller)
    ) {
      // Without other Babel plugins or a project babel config, skip Babel.
      try {
        const result = loadRust('@stylexjs/rust-plugin').transformSync(code, {
          ...options,
          filename,
          inputSourceMap,
          sourceMaps,
          flow: flow ? 'detect' : false,
        });
        for (const warning of result.warnings || []) console.warn(warning);
        for (const line of result.errors || []) console.error(line);
        return result;
      } catch {
        // The Babel path below fails the same way, with Babel's message,
        // file name and code frame for syntax and StyleX errors.
      }
    }
    return babel.transformSync(code, {
      caller,
      cwd,
      ...babelConfig,
      filename,
      inputSourceMap,
      sourceMaps,
      parserOpts: babelConfig.parserOpts ?? {
        plugins: [flow ? 'flow' : 'typescript', ...(jsx ? ['jsx'] : [])],
      },
      plugins: [
        ...plugins,
        [
          compiler === 'rust'
            ? loadRust('@stylexjs/rust-plugin/babel')
            : require('@stylexjs/babel-plugin'),
          options,
        ],
      ],
    });
  }

  function processStylexRules(rules, rulesOptions) {
    const stylex =
      compiler === 'rust'
        ? loadRust('@stylexjs/rust-plugin')
        : require('@stylexjs/babel-plugin');
    return stylex.processStylexRules(rules, rulesOptions);
  }

  return { transform, processStylexRules };
};
