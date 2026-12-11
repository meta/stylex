/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 */

import {
  loadPartialConfigAsync,
  parseAsync,
  transformAsync,
  type PluginItem,
  type TransformCaller,
} from '@babel/core';
import stylexBabelPlugin from '@stylexjs/babel-plugin';
import flowSyntaxPlugin from '@babel/plugin-syntax-flow';
import jsxSyntaxPlugin from '@babel/plugin-syntax-jsx';
import typescriptSyntaxPlugin from '@babel/plugin-syntax-typescript';
import path from 'node:path';
import type { Options, Rule } from '@stylexjs/babel-plugin';
import { transform } from 'lightningcss';
import type { TransformOptions } from 'lightningcss';
import type {
  Plugin,
  PluginContext,
  TransformResult,
  TransformPluginContext,
} from 'rollup';
import browserslist from 'browserslist';
import { browserslistToTargets } from 'lightningcss';
import crypto from 'crypto';
import { createRequire } from 'module';

const IS_DEV_ENV =
  process.env.NODE_ENV === 'development' ||
  process.env.BABEL_ENV === 'development';

// The babel plugin always recognises these on top of any configured source.
const BUILT_IN_IMPORT_SOURCES = ['stylex', '@stylexjs/stylex'];

export type PluginOptions = $ReadOnly<{
  ...Partial<Options>,
  compiler?: 'babel' | 'rust',
  fileName?: string,
  babelConfig?: $ReadOnly<{
    plugins?: $ReadOnlyArray<PluginItem>,
    presets?: $ReadOnlyArray<PluginItem>,
    configFile?: string | false,
  }>,
  useCSSLayers?:
    | boolean
    | $ReadOnly<{
        before?: $ReadOnlyArray<string>,
        after?: $ReadOnlyArray<string>,
        prefix?: string,
      }>,
  lightningcssOptions?: Omit<
    TransformOptions<{}>,
    'code' | 'filename' | 'visitor',
  >,
  ...
}>;

// The parts of @stylexjs/rust-plugin this plugin uses.
type RustCompiler = $ReadOnly<{
  transformSync: (
    code: string,
    options: { +[string]: mixed },
  ) => $ReadOnly<{
    code: string,
    map: mixed,
    metadata: { +stylex: $ReadOnlyArray<Rule> },
    warnings?: $ReadOnlyArray<string>,
    errors?: $ReadOnlyArray<string>,
  }>,
  processStylexRules: typeof stylexBabelPlugin.processStylexRules,
  ...
}>;

// `.js` and `.jsx` files parse as Flow, everything else as TSX.
function syntaxPlugins(filename: string): Array<PluginItem> {
  return [
    /\.jsx?/.test(path.extname(filename))
      ? flowSyntaxPlugin
      : [typescriptSyntaxPlugin, { isTSX: true }],
    jsxSyntaxPlugin,
  ];
}

function replaceFileName(original: string, css: string) {
  if (!original.includes('[hash]')) {
    return original;
  }
  const hash = crypto
    .createHash('sha256')
    .update(css)
    .digest('hex')
    .slice(0, 8);
  return original.replace(/\[hash\]/g, hash);
}

export default function stylexPlugin({
  compiler = 'babel',
  dev = IS_DEV_ENV,
  unstable_moduleResolution = { type: 'commonJS', rootDir: process.cwd() },
  fileName = 'stylex.css',
  babelConfig = {},
  importSources = BUILT_IN_IMPORT_SOURCES,
  useCSSLayers = false,
  lightningcssOptions,
  ...options
}: PluginOptions = {}): Plugin<> {
  const { plugins = [], presets = [], configFile } = babelConfig;
  if (compiler !== 'babel' && compiler !== 'rust') {
    throw new TypeError(
      `@stylexjs/rollup-plugin: compiler must be 'babel' or 'rust', got ${String(JSON.stringify(compiler))}`,
    );
  }
  // @stylexjs/rust-plugin is an optional peer dependency, loaded from the
  // project on first use when `compiler: 'rust'` is set.
  const requireFromCwd = createRequire(
    path.join(process.cwd(), 'package.json'),
  );
  function loadRust(request: string): $FlowFixMe {
    try {
      return requireFromCwd(request);
    } catch (error) {
      if (
        error?.code === 'MODULE_NOT_FOUND' &&
        String(error.message).includes(`'${request}'`)
      ) {
        throw new Error(
          "@stylexjs/rollup-plugin: compiler: 'rust' needs @stylexjs/rust-plugin. Install it in your project.",
          { cause: error },
        );
      }
      throw error;
    }
  }
  const getRust = (): RustCompiler => loadRust('@stylexjs/rust-plugin');
  const getStylexBabelPlugin = () =>
    compiler === 'rust'
      ? loadRust('@stylexjs/rust-plugin/babel')
      : stylexBabelPlugin;

  // Whether Babel finds a project babel.config. The Babel path applies it, so
  // the direct Rust path can only run without one. With `babelrc: false` the
  // answer is the same for every file (a file the config ignores gives null,
  // and also has a config), so it is looked up once per build.
  // `babelConfig.configFile: false` turns the project config off for both.
  let projectBabelConfig: ?Promise<boolean> = null;
  function hasProjectBabelConfig(
    filename: string,
    caller: TransformCaller,
  ): Promise<boolean> | boolean {
    if (configFile === false) return false;
    projectBabelConfig ??= loadPartialConfigAsync({
      babelrc: false,
      ...(configFile !== undefined && { configFile }),
      filename,
      caller,
    }).then((partial) => partial == null || partial.config != null);
    return projectBabelConfig;
  }

  // The Rust compiler's direct API, with the options the Babel path passes.
  async function runRustTransform(inputCode: string, filename: string) {
    let result;
    try {
      result = getRust().transformSync(inputCode, {
        ...options,
        importSources,
        dev,
        unstable_moduleResolution,
        filename,
        sourceMaps: true,
        // Parse like the Babel path: `.js` and `.jsx` files read Flow types
        // even without a pragma, as Babel's flow plugin does. Other files
        // parse as TSX.
        flow: /\.jsx?/.test(path.extname(filename)) ? 'detect' : false,
      });
    } catch (error) {
      // A syntax error fails Babel's parse too. Throw Babel's error so it
      // reads the same as on the Babel path.
      await parseAsync(inputCode, {
        babelrc: false,
        configFile: false,
        filename,
        plugins: syntaxPlugins(filename),
      });
      // Otherwise report it as @babel/core reports a plugin's error.
      if (error != null && typeof error === 'object') {
        error.message = `${path.resolve(filename)}: ${error.message}`;
        error.code ??= 'BABEL_TRANSFORM_ERROR';
      }
      throw error;
    }
    for (const warning of result.warnings ?? []) console.warn(warning);
    // Option diagnostics, logged for every file as the Babel plugin does.
    for (const line of result.errors ?? []) console.error(line);
    return result;
  }

  const gateImportSources = [...BUILT_IN_IMPORT_SOURCES, ...importSources];
  let stylexRules: { [string]: $ReadOnlyArray<Rule> } = {};
  return {
    name: 'rollup-plugin-stylex',
    buildStart() {
      stylexRules = {};
      projectBabelConfig = null;
    },
    generateBundle(this: PluginContext) {
      const rules: Array<Rule> = Object.values(stylexRules).flat();
      if (rules.length > 0) {
        const processStylexRules =
          compiler === 'rust'
            ? getRust().processStylexRules
            : stylexBabelPlugin.processStylexRules;
        const collectedCSS = processStylexRules(rules, {
          useLayers: useCSSLayers,
          enableLTRRTLComments: options?.enableLTRRTLComments,
        });

        // Process the CSS using lightningcss
        const { code } = transform({
          targets: browserslistToTargets(browserslist()),
          ...lightningcssOptions,
          filename: 'stylex.css',
          code: Buffer.from(collectedCSS),
        });

        // Convert the Buffer back to a string
        const processedCSS = code.toString();

        // This is the intended API, but Flow doesn't support this pattern.
        // $FlowExpectedError[object-this-reference]
        this.emitFile({
          fileName: replaceFileName(fileName, processedCSS),
          source: processedCSS,
          type: 'asset',
        });
      }
    },
    shouldTransformCachedModule({ code: _code, id, meta }) {
      stylexRules[id] = meta.stylex;
      return false;
    },
    async transform(
      this: TransformPluginContext,
      inputCode: string,
      id: string,
    ): Promise<null | TransformResult> {
      if (
        !gateImportSources.some((importName) =>
          typeof importName === 'string'
            ? inputCode.includes(importName)
            : inputCode.includes(importName.from),
        )
      ) {
        // In rollup, returning null from any plugin phase means
        // "no changes made".
        return null;
      }

      const caller: TransformCaller = {
        name: '@stylexjs/rollup-plugin',
        supportsStaticESM: true,
        supportsDynamicImport: true,
        supportsTopLevelAwait: !inputCode.includes('require('),
        supportsExportNamespaceFrom: true,
      };
      const result =
        compiler === 'rust' &&
        plugins.length === 0 &&
        presets.length === 0 &&
        !(await hasProjectBabelConfig(id, caller))
          ? await runRustTransform(inputCode, id)
          : await transformAsync(inputCode, {
              babelrc: false,
              ...(configFile !== undefined && { configFile }),
              filename: id,
              presets,
              plugins: [
                ...plugins,
                ...syntaxPlugins(id),
                getStylexBabelPlugin().withOptions({
                  ...options,
                  importSources,
                  dev,
                  unstable_moduleResolution,
                }),
              ],
              caller,
            });
      if (result == null) {
        console.warn('stylex: transformAsync returned null');
        return { code: inputCode };
      }
      const { code, map, metadata } = result;
      if (code == null) {
        console.warn('stylex: transformAsync returned null code');
        return { code: inputCode };
      }

      // $FlowExpectedError[object-this-reference]
      const self = this;

      if (self.meta.watchMode) {
        const ast = self.parse(code);
        for (const stmt of ast.body) {
          if (stmt.type === 'ImportDeclaration') {
            const resolved = await self.resolve(stmt.source.value, id);
            if (resolved && !resolved.external) {
              const result = await self.load(resolved);
              if (result && result.meta && 'stylex' in result.meta) {
                stylexRules[resolved.id] = result.meta.stylex;
              }
            }
          }
        }
      }

      if (
        !options.runtimeInjection &&
        (metadata as $FlowFixMe).stylex != null &&
        (metadata as $FlowFixMe).stylex.length > 0
      ) {
        stylexRules[id] = (metadata as $FlowFixMe).stylex;
      }

      return { code, map: map as $FlowFixMe, meta: metadata as $FlowFixMe };
    },
  };
}
