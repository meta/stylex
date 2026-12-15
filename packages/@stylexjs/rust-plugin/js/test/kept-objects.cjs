#!/usr/bin/env node
'use strict';
// A styles object that a bailed props() call reads by name stays in the output. Babel's
// reference scan skips props() calls, so it removes the object and its output reads an
// undeclared name (DIFFERENCES.md).
//   node js/test/kept-objects.cjs
const assert = require('node:assert');
const { transformSync } = require('../index.js');

const code = transformSync(
  "import * as stylex from '@stylexjs/stylex';\n" +
    "const styles = stylex.create({a: {padding: 0}, b: {color: 'red'}});\n" +
    'export function f(c) { return stylex.props(x.y, c ? styles : null); }\n' +
    'export function g(c) { return stylex.props(c && styles.a, styles.b); }\n',
  { filename: '/app/a.js', styleResolution: 'application-order' },
).code;
assert.match(code, /const styles = \{/);
assert.match(code, /stylex\.props\(x\.y, c \? styles : null\)/);
// A `var` declared again with the styles object: the reference is still the object.
const redeclared = transformSync(
  "import * as stylex from '@stylexjs/stylex';\n" +
    'var styles; var styles = stylex.create({a: {padding: 0}});\n' +
    'export function F(x, pick) { return stylex.props(x.y, pick(styles)); }\n',
  { filename: '/app/b.js' },
).code;
assert.match(redeclared, /var styles = \{/);
console.log('kept-objects: ok');
