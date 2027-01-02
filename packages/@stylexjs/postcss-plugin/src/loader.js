/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

const { isDeepStrictEqual } = require('node:util');
const createCompiler = require('./compiler');
const { DEFAULT_IMPORT_SOURCES } = require('./discovery');

// One compiler per options, so Babel config lookups are shared. Options that JSON cannot
// hold (functions) get a compiler per file.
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

// A webpack and Turbopack loader for files that import StyleX. The PostCSS plugin collects
// the CSS.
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
        sourceMaps: this.sourceMap !== false,
      })
    : null;
  if (result == null) {
    this.callback(null, source, inputSourceMap);
  } else {
    this.callback(null, result.code, result.map ?? undefined);
  }
};
