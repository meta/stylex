#!/usr/bin/env node
'use strict';
// transformSync returns a source map when Babel's `sourceMaps` option asks for one (true,
// 'inline' or 'both'), and none otherwise. The map points each named token at its name.
//   node js/test/source-maps.cjs     (from any directory)
const assert = require('node:assert');
const path = require('node:path');

const pluginRoot = path.resolve(__dirname, '../../../../../packages/@stylexjs/babel-plugin');
const { decode } = require(require.resolve('@jridgewell/sourcemap-codec', { paths: [pluginRoot] }));
const { transformSync } = require('../index.js');

const code = "import * as stylex from '@stylexjs/stylex';\nconst styles = stylex.create({ root: { color: 'red' } });\nexport function f(x) {\n  return stylex.props(styles.root, x);\n}\n";
const lines = code.split('\n');

for (const sourceMaps of [true, 'inline', 'both']) {
  const { map } = transformSync(code, { filename: '/app/a.js', sourceMaps });
  assert.ok(map != null, `sourceMaps: ${sourceMaps} returns a map`);
  let named = 0;
  for (const segments of decode(map.mappings)) {
    for (const [, , line, column, name] of segments) {
      if (name == null) continue;
      named++;
      assert.ok(lines[line].startsWith(map.names[name], column), `${map.names[name]} maps to ${line + 1}:${column}`);
    }
  }
  assert.ok(named >= 3, `${named} named segments`);
}
for (const sourceMaps of [undefined, false]) {
  assert.strictEqual(transformSync(code, { filename: '/app/a.js', sourceMaps }).map ?? null, null, `sourceMaps: ${sourceMaps}`);
}
console.log('source maps: ok');
