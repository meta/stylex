#!/usr/bin/env node
'use strict';
// transformSync returns a source map only when Babel's `sourceMaps` option asks for one.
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
for (const plain of ['const sx = 1;', 'export const C = () => <X sx ={props} />;', 'const a = 1; const a = 2; // <div sx /* ok */ = {x} />']) {
  assert.strictEqual(transformSync(plain, { filename: '/app/a.js', sourceMaps: true }).map ?? null, null, plain);
}
console.log('source maps: ok');
