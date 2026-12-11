#!/usr/bin/env node
'use strict';
// js/babel.js finds the node each edit belongs to without building a Babel path for every sibling
// of a long list (`path.get('list.i')` builds one for each element first), so a file with thousands
// of StyleX calls in one array, or thousands of statements, compiles in linear time.
//   node js/test/babel-scaling.cjs     (from any directory)
const assert = require('node:assert');
const path = require('node:path');

const pluginRoot = path.resolve(__dirname, '../../../../../packages/@stylexjs/babel-plugin');
const req = (m) => require(require.resolve(m, { paths: [pluginRoot] }));
const babel = req('@babel/core');
const { NodePath } = req('@babel/traverse');
const adapter = require('../babel.js');

// Babel paths looked up while compiling `code`.
function pathLookups(code) {
  const get = NodePath.get;
  let n = 0;
  NodePath.get = function (...args) {
    n++;
    return get.apply(this, args);
  };
  try {
    const out = babel.transformSync(code, {
      filename: '/app/scaling.js',
      babelrc: false,
      configFile: false,
      plugins: [[adapter, { unstable_moduleResolution: { type: 'commonJS' } }]],
    });
    assert.match(out.code, /className|x[a-z0-9]+/);
  } finally {
    NodePath.get = get;
  }
  return n;
}

const head = "import * as stylex from '@stylexjs/stylex';\n";
const shapes = {
  'one array of create() calls': (n) =>
    `${head}export const all = [\n${Array.from({ length: n }, (_, i) => `  stylex.create({ k${i}: { color: 'red', marginTop: ${i} } }),`).join('\n')}\n];\n`,
  'many statements': (n) =>
    `${head}${Array.from({ length: n }, (_, i) => `const s${i} = stylex.create({ a: { padding: ${i} } });\nexport const p${i} = stylex.props(s${i}.a);`).join('\n')}\n`,
};

for (const [name, make] of Object.entries(shapes)) {
  const small = pathLookups(make(250));
  const large = pathLookups(make(1000));
  // Linear work grows about 4x from 250 to 1000 calls; quadratic grows 16x.
  assert.ok(large < small * 6, `${name}: ${small} path lookups for 250 calls, ${large} for 1000`);
}
console.log('babel scaling: ok');
