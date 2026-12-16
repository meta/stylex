/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 */

import type { Rule } from '@stylexjs/babel-plugin';

import path from 'node:path';
import * as babel from '@babel/core';
import styleXPlugin from '@stylexjs/babel-plugin';
import {
  copyFile,
  getInputDirectoryFiles,
  isJSFile,
  writeCompiledCSS,
  writeCompiledJS,
  getRelativePath,
  isDir,
} from './files';
import type { TransformConfig } from './config';
import ansis from 'ansis';
import fs from 'node:fs';
import { createRequire } from 'module';
import {
  writeCache,
  readCache,
  computeFilePathHash,
  computeStyleXConfigHash,
  computeBabelRCHash,
  getDefaultCachePath,
} from './cache';
import {
  createImportPlugin,
  createModuleImportModifierPlugin,
} from './plugins';

type RustCompiler = $ReadOnly<{
  transformSync: (
    code: string,
    options: { +[string]: mixed },
  ) => $ReadOnly<{
    code: string,
    metadata: { +stylex: Array<Rule> },
    warnings?: $ReadOnlyArray<string>,
    errors?: $ReadOnlyArray<string>,
  }>,
  processStylexRules: typeof styleXPlugin.processStylexRules,
  ...
}>;

function getCompiler(config: TransformConfig): 'babel' | 'rust' {
  const { compiler = 'babel' } = config;
  if (compiler !== 'babel' && compiler !== 'rust') {
    throw new TypeError(
      `@stylexjs/cli: compiler must be 'babel' or 'rust', got ${String(JSON.stringify(compiler))}`,
    );
  }
  return compiler;
}

// An optional peer dependency, loaded from the project on first use.
function loadRust(request: string): $FlowFixMe {
  try {
    return createRequire(path.join(process.cwd(), 'package.json'))(request);
  } catch (error) {
    if (
      error?.code === 'MODULE_NOT_FOUND' &&
      String(error.message).includes(`'${request}'`)
    ) {
      throw new Error(
        "@stylexjs/cli: compiler: 'rust' needs @stylexjs/rust-plugin. Install it in your project.",
        { cause: error },
      );
    }
    throw error;
  }
}
const getRust = (): RustCompiler => loadRust('@stylexjs/rust-plugin');

export async function compileDirectory(
  config: TransformConfig,
  filesToCompile?: Array<string>,
  filesToDelete?: Array<string>,
) {
  if (filesToDelete) {
    filesToDelete.forEach((file) => {
      config.state.styleXRules.delete(file);
      const parsed = path.parse(file);
      const isCompiled =
        isJSFile(file) && !parsed.dir.startsWith('node_modules');
      // Compiled files are written with a .js extension, which a source of
      // the same name and another extension may also write.
      const outputFile = isCompiled
        ? path.join(parsed.dir, `${parsed.name}.js`)
        : file;
      const outputPath = path.join(config.output, outputFile);
      const otherSource =
        isCompiled &&
        ['.js', '.ts', '.jsx', '.tsx', '.cjs', '.mjs'].some((ext) => {
          const source = path.join(parsed.dir, parsed.name + ext);
          return (
            source !== file && fs.existsSync(path.join(config.input, source))
          );
        });
      if (!otherSource && fs.existsSync(outputPath)) {
        try {
          fs.rmSync(outputPath);
        } catch (err) {
          console.error('[stylex] failed to delete file: ', err);
        }
      }
    });
  }
  const dirFiles = filesToCompile ?? getInputDirectoryFiles(config.input);
  for (const filePath of dirFiles) {
    const parsed = path.parse(filePath);
    if (isJSFile(filePath) && !parsed.dir.startsWith('node_modules')) {
      console.log(
        `${ansis.green('[stylex]')} transforming ${path.join(config.input, filePath)}`,
      );
      try {
        await compileFile(filePath, config);
      } catch (transformError) {
        throw transformError;
      }
    } else {
      const src = path.join(config.input, filePath);
      const dst = path.join(config.output, filePath);
      if (!isDir(src)) {
        console.log(
          `${ansis.green('[stylex]')} copying ${path.join(config.input, filePath)}`,
        );
        copyFile(src, dst);
      }
    }
  }

  const processStylexRules =
    getCompiler(config) === 'rust'
      ? getRust().processStylexRules
      : styleXPlugin.processStylexRules;
  const compiledCSS = await processStylexRules(
    Array.from(config.state.styleXRules.values()).flat(),
    {
      useLayers: config.useCSSLayers,
      enableLTRRTLComments: config.styleXConfig?.enableLTRRTLComments,
    },
  );

  const cssBundlePath = path.join(config.output, config.styleXBundleName);
  if (config.state.compiledCSSDir == null) {
    config.state.compiledCSSDir = cssBundlePath;
  }
  writeCompiledCSS(
    config.state.compiledCSSDir != null
      ? config.state.compiledCSSDir
      : cssBundlePath,
    compiledCSS,
  );
}

export async function compileFile(
  filePath: string,
  config: TransformConfig,
): Promise<?string> {
  const inputFilePath = path.join(config.input, filePath);
  const outputFilePath = path.join(config.output, filePath);
  const cachePath = config.cachePath || getDefaultCachePath();

  const inputHash = await computeFilePathHash(inputFilePath);
  let oldOutputHash = null;
  if (fs.existsSync(outputFilePath)) {
    oldOutputHash = await computeFilePathHash(outputFilePath);
  }

  const configHash = computeStyleXConfigHash(config);
  const babelHash = await computeBabelRCHash(inputFilePath);

  const cacheData = await readCache(cachePath, filePath);

  if (
    cacheData &&
    cacheData.inputHash === inputHash &&
    oldOutputHash &&
    cacheData.outputHash === oldOutputHash &&
    cacheData.configHash === configHash &&
    cacheData.babelHash === babelHash
  ) {
    console.log(`[stylex] Using cached CSS for: ${filePath}`);
    config.state.styleXRules.set(filePath, cacheData.collectedCSS);
    return;
  }

  const [code, rules] = await transformFile(
    inputFilePath,
    outputFilePath,
    config,
  );

  if (code != null) {
    config.state.compiledJS.set(filePath, code);
    config.state.styleXRules.set(filePath, rules);

    writeCompiledJS(outputFilePath, code);

    const newOutputHash = await computeFilePathHash(outputFilePath);

    await writeCache(cachePath, filePath, {
      inputHash,
      outputHash: newOutputHash,
      collectedCSS: rules,
      configHash,
      babelHash,
    });
  }
}

export async function transformFile(
  inputFilePath: string,
  outputFilePath: string,
  config: TransformConfig,
): Promise<[?string, Array<Rule>]> {
  const relativeImport = getRelativePath(
    outputFilePath,
    config.state.compiledCSSDir != null
      ? config.state.compiledCSSDir
      : path.join(config.output, config.styleXBundleName),
  );

  const compiler = getCompiler(config);
  const styleXOptions = {
    unstable_moduleResolution: {
      type: 'commonJS',
      // This assumes that your input and output are in the same directory
      rootDir: path.parse(config.output).dir,
    },
    ...(config.styleXConfig as $FlowFixMe),
    rewriteAliases: true,
  };
  // The direct path, when no Babel plugins, presets or project babel.config apply.
  if (
    compiler === 'rust' &&
    config.babelPresets.length === 0 &&
    (config.babelPluginsPre ?? []).length === 0 &&
    (config.babelPluginsPost ?? []).length === 0 &&
    (config.modules_EXPERIMENTAL ?? []).length === 0 &&
    !(await hasProjectBabelConfig(inputFilePath))
  ) {
    try {
      return await transformFileDirect(
        inputFilePath,
        styleXOptions,
        relativeImport,
      );
    } catch {
      // The Babel path below fails the same way, with Babel's message and code frame.
    }
  }

  const result = await babel.transformFileAsync(inputFilePath, {
    babelrc: false,
    presets: config.babelPresets,
    plugins: [
      ...(config.babelPluginsPre ?? []),
      createModuleImportModifierPlugin(outputFilePath, config),
      [
        compiler === 'rust'
          ? loadRust('@stylexjs/rust-plugin/babel')
          : styleXPlugin,
        styleXOptions,
      ],
      createImportPlugin(relativeImport),
      ...(config.babelPluginsPost ?? []),
    ],
  });
  if (result == null) {
    throw new Error(`[stylex] failed to transform file ${inputFilePath}`);
  }
  const { code, metadata } = result;

  const styleXRules: Array<Rule> = (metadata as $FlowFixMe).stylex;

  return [code, styleXRules];
}

// Whether Babel finds a project babel.config, which rules out the direct path.
// With `babelrc: false` the answer is the same per working directory, so it is cached.
const projectBabelConfigs: Map<string, Promise<boolean>> = new Map();
function hasProjectBabelConfig(filename: string): Promise<boolean> {
  const cwd = process.cwd();
  let found = projectBabelConfigs.get(cwd);
  if (found == null) {
    found = babel
      .loadPartialConfigAsync({ babelrc: false, filename })
      .then((partial) => partial == null || partial.config != null);
    projectBabelConfigs.set(cwd, found);
  }
  return found;
}

// The Babel path's options, and the CSS bundle import where createImportPlugin puts it.
async function transformFileDirect(
  inputFilePath: string,
  styleXOptions: { +[string]: mixed },
  relativeImport: string,
): Promise<[?string, Array<Rule>]> {
  const source = await fs.promises.readFile(inputFilePath, 'utf8');
  const result = getRust().transformSync(source, {
    ...styleXOptions,
    filename: inputFilePath,
    // `.js` and `.jsx` files read Flow types even without a pragma.
    flow: /\.jsx?/.test(path.extname(inputFilePath)) ? 'detect' : false,
  });
  const { code } = result;
  // Throws on syntax Babel cannot parse without presets, as the Babel path does.
  const ast = babel.parseSync(code, {
    babelrc: false,
    configFile: false,
    filename: inputFilePath,
    sourceType: 'module',
  });
  for (const warning of result.warnings ?? []) console.warn(warning);
  // Option diagnostics, logged for every file as the Babel plugin does.
  for (const line of result.errors ?? []) console.error(line);
  // After the last import. Re-exports load in order with imports, so this keeps CSS order.
  const body = ast?.program?.body ?? [];
  const css = `import ${JSON.stringify(relativeImport)};`;
  const lastImport = body.findLast((node) => node.type === 'ImportDeclaration');
  const [at, insert] =
    lastImport == null && body.length > 0
      ? [body[0].start, `${css}\n`]
      : [lastImport?.end ?? code.length, `\n${css}`];
  return [code.slice(0, at) + insert + code.slice(at), result.metadata.stylex];
}
