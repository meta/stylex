#!/usr/bin/env node
'use strict';
// A styles object a bailed props() reads by name stays. Babel removes it (DIFFERENCES.md).
//   node js/test/kept-objects.cjs
const assert = require('node:assert');
const babel = require('@babel/core');
const adapter = require('../babel.js');
const { canonCode } = require('../../tests/correctness/canon.cjs');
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

// Babel leaves a dangling reference here. Check both Rust entry points against
// the equivalent explicit argument list, including the order of overrides.
const filename = '/app/spread.jsx';
const header = "import * as stylex from '@stylexjs/stylex';\n";
const styles = "const s = stylex.create({a: {padding: 4, color: 'red'}, b: {color: 'blue'}});\n";
const call = 'stylex.props(...Object.values(s))';
const render = `export const C = () => ${call};`;
for (const transform of [
  (code) => transformSync(code, { filename }),
  (code) => babel.transformSync(code, { filename, babelrc: false, configFile: false, parserOpts: { plugins: ['jsx'] }, plugins: [adapter] }),
]) {
  for (const use of [
    render,
    'export const C = () => stylex.props(...Object.values(s), s.a);',
    'export const C = () => stylex.attrs(...Object.values(s));',
    `export const C = () => <div {...${call}} />;`,
  ]) {
    const actual = transform(header + styles + use);
    const expected = transform(header + styles + use.replace('...Object.values(s)', 's.a, s.b'));
    assert.doesNotMatch(actual.code, /\bs\b|stylex\.(props|attrs)\(/);
    assert.match(actual.code, /\bclass(Name)?\b/);
    assert.strictEqual(canonCode(actual.code), canonCode(expected.code));
    assert.deepStrictEqual(actual.metadata.stylex, expected.metadata.stylex);
  }

  // Array indices come first, even the ten-digit ones. The non-index key wins.
  const numeric = "const s = stylex.create({z: {color: 'red'}, 1000000000: {color: 'blue'}});";
  const ordered = transform(header + numeric + render);
  const explicit = transform(header + numeric + render.replace('...Object.values(s)', 's[1000000000], s.z'));
  assert.doesNotMatch(ordered.code, /\bs\b|stylex\.props\(/);
  assert.strictEqual(canonCode(ordered.code), canonCode(explicit.code));
  assert.deepStrictEqual(ordered.metadata.stylex, explicit.metadata.stylex);

  for (const body of [
    styles + render + 'export {s};',
    styles + render + 'export const keep = s.a;',
    styles + render + 'const alias = s; delete alias.a;',
    styles + 'function edit(x) { delete x.a; } edit(s);' + render,
    styles + 'const alias = s.a; delete alias.color;' + render,
    styles + render.replace('()', '(Object)'),
    styles + render.replace('()', '(stylex)'),
    styles + render.replace('values(s)', 'values(s, sideEffect())'),
    styles + render.replace('props(', 'props(other, '),
    styles + 'delete s.a;' + render,
    'export const early = ' + call + ';' + styles,
    'const s = stylex.create({a: x => ({color: x})});' + render,
  ]) {
    const { code } = transform(header + body);
    assert.match(code, /const s\s*=\s*\{/);
    assert.match(code, /\.\.\.Object\.values\(s/);
  }
  const shadow = transform(header + styles + render.replace('()', '(s)'));
  assert.match(shadow.code, /\.\.\.Object\.values\(s\)/);
  assert.doesNotMatch(shadow.code, /const s\s*=/);
}
console.log('kept-objects: ok');
