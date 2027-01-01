// Babel evaluates a dynamic style's elements in order, so an earlier one can fail before an
// inline value's unit wrapper.

const H = "import * as stylex from '@stylexjs/stylex';\n";

function outcome(compile, code) {
  try {
    const r = compile(H + code);
    return { rules: r.metadata.stylex.map((x) => x[0]) };
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

const use = (call) => `export function C({p}) { return <div {...stylex.props(p ? [${call}] : null)} />; }\n`;
const programs = {
  'static-part-first': "export const styles = stylex.create({root: (v) => ({color: 'red', width: v})});\n" + use('styles.root(1)'),
  'typed-unit-wrapper': 'export const styles = stylex.create({root: (v: number) => ({height: v})});\n' + use('styles.root()'),
};

const cases = {};
// Keep the line terminator between a parameter comment and the generated comma or closing paren.
for (const [name, params] of [
  ['comment-before-close', 'x // width in pixels\n  '],
  ['comment-before-comma', 'x: number // width in pixels\r, y: number'],
]) {
  cases[name] = (compile) => compile(H + 'export const styles = stylex.create({box: (' + params + ') => ({width: x})});\n').code;
}
for (const [name, code] of Object.entries(programs)) cases[name] = (compile) => outcome(compile, code);
// Babel prints a folded array value as an object keyed by index (convertObjectToAST).
cases['array-value-printed'] = (compile) => {
  const path = require('node:path');
  const SM = process.env.STYLEX_MAIN || path.resolve(__dirname, '../../../../../..');
  const parser = require(require.resolve('@babel/parser', { paths: [SM] }));
  const code = compile(H + "export const styles = stylex.create({root: (v) => ({textShadow: [v, '-1']})});\n" + use('styles.root(1)')).code;
  let found = null;
  const walk = (n) => {
    if (n == null || typeof n !== 'object') return;
    if (n.type === 'ObjectProperty' && (n.key.value ?? n.key.name) === '--x-textShadow') found = n.value.type;
    for (const v of Object.values(n)) (Array.isArray(v) ? v : [v]).forEach(walk);
  };
  walk(parser.parse(code, { sourceType: 'module', plugins: ['jsx'] }).program);
  return found;
};
// Babel's `isMutated` counts `styles.fill(...)` as a mutation, so props() stays.
for (const [name, key] of [
  ['mutating-method-name', 'fill'],
  ['mutating-method-name-push', 'push'],
  ['plain-method-name', 'tint'],
]) {
  cases[name] = (compile) => {
    const code = compile(
      H +
        `const styles = stylex.create({${key}: (c) => ({fill: c})});\n` +
        `const C = {a: '#fff'};\nexport function F() { const v = styles.${key}(C.a); return stylex.props(v); }\n`,
    ).code;
    return code.slice(code.indexOf('export function F'));
  };
}
// A styles object reassigned before the dynamic call: Babel cannot evaluate the call either.
cases['reassigned-styles-object'] = (compile) => {
  const code = compile(
    H +
      'let styles = stylex.create({tint: (c) => ({color: c})});\n' +
      "export function F(c) { styles = {tint: () => null}; const v = styles.tint('#fff'); return stylex.props(c ? [v] : null); }\n",
  ).code;
  return code.slice(code.indexOf('export function F'));
};
module.exports = cases;
