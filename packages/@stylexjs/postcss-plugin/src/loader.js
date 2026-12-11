/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

const createCompiler = require('./compiler');

const DEFAULT_IMPORT_SOURCES = ['@stylexjs/stylex', 'stylex'];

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
    ? createCompiler({ compiler: 'babel', ...options }).transform(
        this.resourcePath,
        source,
        { inputSourceMap: inputSourceMap || undefined, sourceMaps: true },
      )
    : null;
  if (result == null) {
    this.callback(null, source, inputSourceMap);
  } else {
    this.callback(null, result.code, result.map ?? undefined);
  }
};
