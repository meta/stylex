/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// Flow files compile like the Babel plugin behind hermes-parser, and the output keeps the
// authored Flow syntax, formatting and comments around what StyleX rewrote.

const { test } = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const babel = require('@babel/core');
const { transformSync } = require('..');

const filename = path.join(__dirname, 'fixtures', 'flow-syntax', 'Component.js');
const options = {
  unstable_moduleResolution: { type: 'commonJS', rootDir: path.dirname(filename) },
  runtimeInjection: false,
};
const header = `// @flow
import * as stylex from '@stylexjs/stylex';
const styles = stylex.create({a: {color: 'red'}, b: {color: 'blue'}});
`;

function babelMetadata(code, extra = {}) {
  return babel.transformSync(code, {
    filename,
    babelrc: false,
    configFile: false,
    plugins: [
      require.resolve('babel-plugin-syntax-hermes-parser'),
      [require('@stylexjs/babel-plugin'), { ...options, ...extra }],
    ],
  }).metadata.stylex;
}

function compile(body, extra = {}) {
  const code = header + body;
  const native = transformSync(code, { ...options, ...extra, filename });
  assert.deepEqual(native.metadata.stylex, babelMetadata(code, extra));
  return native.code;
}

test('match expressions and statements compile and stay in the output', () => {
  const props = compile(`export function f(x: string) {
  return stylex.props(match (x) { 'a' => styles.a, _ => styles.b });
}
`);
  assert.match(props, /match \(x\) \{ 'a' => /);
  const nearby = compile(`export function f(x: string) {
  match (x) { 'a' => { g(); } _ => {} }
  return stylex.props(styles.a);
}
`);
  assert.match(nearby, /match \(x\) \{ 'a' => \{ g\(\); \} _ => \{\} \}/);
});

test('function types with unnamed params and inline interfaces parse', () => {
  const code = compile(`type Rtl = {[key: string]: (
  $ReadOnly<[string, string]>,
  options: Options,
) => ?string};
type Container = interface extends Element {_root?: mixed} | Document;
export const p = stylex.props(styles.a);
`);
  assert.match(code, /type Container = interface extends Element/);
});

test('component, hook and enum declarations keep their syntax', () => {
  const code = compile(`enum Size {Small, Large}
export component Box(size: Size) renders? Inner {
  return <div {...stylex.props(size === Size.Small ? styles.a : styles.b)} />;
}
hook useStyles(): mixed { return stylex.props(styles.a); }
export {useStyles};
`);
  assert.match(code, /^enum Size \{Small, Large\}$/m);
  assert.match(code, /^export component Box\(size: Size\) renders\? Inner \{$/m);
  assert.match(code, /^hook useStyles\(\): mixed \{/m);
});

test('a class is edited member by member', () => {
  const code = compile(`export default class Footer extends React.PureComponent<Props> {
  #ready(): boolean {
    // first
    f();
    // second
    return true;
  }
  label: string = 'x';
  render(): React.Node {
    // before
    const content = (
      <div {...stylex.props(styles.a)}>
      </div>
    );
    // after
    return content;
  }
}
`);
  assert.match(code, /^export default class Footer extends React\.PureComponent<Props> \{$/m);
  assert.match(code, /^ {2}#ready\(\): boolean \{\n {4}\/\/ first\n {4}f\(\);\n {4}\/\/ second\n/m);
  assert.match(code, /^ {4}\/\/ before\n {4}const content = \(\n {6}<div\s+className="[^"]+"\s*>/m);
  assert.match(code, /^ {4}\/\/ after\n {4}return content;$/m);
});

test('dev line numbers come from the Flow parse', () => {
  const code = compile(
    `import typeof T from 'react';
export function C(): React.Node {
  return <div {...stylex.props(styles.a)} />;
}
`,
    { dev: true, debug: true },
  );
  assert.match(code, /data-style-src="[^"]*Component\.js:3"/);
});
