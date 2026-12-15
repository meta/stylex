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

// Babel paths looked up, and array elements read, while compiling `code`. A plugin that runs
// first wraps the long lists to count index reads.
function work(code) {
  const get = NodePath.get;
  const counts = { lookups: 0, reads: 0 };
  const counted = (list) =>
    new Proxy(list, {
      get(target, key, receiver) {
        if (typeof key === 'string' && /^\d+$/.test(key)) counts.reads++;
        return Reflect.get(target, key, receiver);
      },
    });
  const wrap = () => ({
    visitor: {
      Program(path) {
        path.node.body = counted(path.node.body);
        path.traverse({
          ArrayExpression(p) {
            p.node.elements = counted(p.node.elements);
          },
        });
      },
    },
  });
  NodePath.get = function (...args) {
    counts.lookups++;
    return get.apply(this, args);
  };
  try {
    const out = babel.transformSync(code, {
      filename: '/app/scaling.js',
      babelrc: false,
      configFile: false,
      plugins: [wrap, [adapter, { unstable_moduleResolution: { type: 'commonJS' } }]],
    });
    assert.doesNotMatch(out.code, /stylex\.create\(/);
  } finally {
    NodePath.get = get;
  }
  return counts;
}

const head = "import * as stylex from '@stylexjs/stylex';\n";
const shapes = {
  'one array of create() calls': (n) =>
    `${head}export const all = [\n${Array.from({ length: n }, (_, i) => `  stylex.create({ k${i}: { color: 'red', marginTop: ${i} } }),`).join('\n')}\n];\n`,
  'many statements': (n) =>
    `${head}${Array.from({ length: n }, (_, i) => `const s${i} = stylex.create({ a: { padding: ${i} } });\nexport const p${i} = stylex.props(s${i}.a);`).join('\n')}\n`,
};

for (const [name, make] of Object.entries(shapes)) {
  const small = work(make(250));
  const large = work(make(1000));
  // Linear work grows about 4x from 250 to 1000 calls; quadratic grows 16x.
  // Babel's own statement removal walks the body, so element reads are checked on the array.
  for (const k of name === 'many statements' ? ['lookups'] : ['lookups', 'reads']) {
    assert.ok(large[k] < small[k] * 6, `${name}: ${small[k]} ${k} for 250 calls, ${large[k]} for 1000`);
  }
}
console.log('babel scaling: ok');
