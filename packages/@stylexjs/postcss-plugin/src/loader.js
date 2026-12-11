/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

const { isDeepStrictEqual } = require('node:util');
const createCompiler = require('./compiler');

const DEFAULT_IMPORT_SOURCES = ['@stylexjs/stylex', 'stylex'];

// One compiler per options, so its per-directory Babel config lookups are
// shared by every file. Options JSON cannot hold (functions, for webpack) get
// a compiler for each file.
const compilers = new Map();
function compilerFor(options) {
  const key = JSON.stringify(options);
  let compiler = compilers.get(key);
  if (compiler == null) {
    compiler = createCompiler({ compiler: 'babel', ...options });
    if (isDeepStrictEqual(JSON.parse(key), options)) {
      compilers.set(key, compiler);
    }
  }
  return compiler;
}

// A webpack and Turbopack loader that compiles StyleX in files that import it
// and passes other files through. Its options are the PostCSS plugin's.
// It emits no CSS: the PostCSS plugin collects it.
module.exports = function stylexLoader(source, inputSourceMap) {
  const options = this.getOptions();
  const importSources = options.importSources ?? DEFAULT_IMPORT_SOURCES;
  const importsStylex = importSources.some((importSource) =>
    source.includes(
      typeof importSource === 'string' ? importSource : importSource.from,
    ),
  );
  const result = importsStylex
    ? compilerFor(options).transform(this.resourcePath, source, {
        inputSourceMap: inputSourceMap || undefined,
        sourceMaps: true,
      })
    : null;
  if (result == null) {
    this.callback(null, source, inputSourceMap);
  } else {
    this.callback(null, result.code, result.map ?? undefined);
  }
};
