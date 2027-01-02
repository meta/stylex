// Babel keeps a namespace read outside a compiled `props()` call, and the null values of one
// that a bailed `props()` call cannot evaluate.

const path = require('node:path');

const SM = process.env.STYLEX_MAIN || path.resolve(__dirname, '../../../../../..');
const parser = require(require.resolve('@babel/parser', { paths: [SM] }));

const H = "import * as stylex from '@stylexjs/stylex';\n";

// The `styles` object as [namespace, [key, value]...], or how the compile failed.
function kept(compile, code, opts = {}) {
  let r;
  try {
    r = compile(H + code, { styleResolution: 'legacy-expand-shorthands', ...opts });
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
  const ast = parser.parse(r.code, { sourceType: 'module', plugins: ['jsx', 'flow'] });
  for (const st of ast.program.body) {
    if (st.type !== 'VariableDeclaration') continue;
    for (const d of st.declarations) {
      if (d.id.name !== 'styles') continue;
      if (!d.init || d.init.type !== 'ObjectExpression') return { init: d.init && d.init.type };
      return d.init.properties.map((p) => [
        p.key.name ?? p.key.value,
        p.value.type === 'ObjectExpression'
          ? p.value.properties.map((q) => [q.key.name ?? q.key.value, q.value.type === 'NullLiteral' ? null : q.value.value])
          : p.value.type,
      ]);
    }
  }
  return 'removed';
}

const S = "let styles = stylex.create({a: {paddingInline: 4, color: 'red'}, b: {color: 'blue'}, c: {margin: 0}});\n";
const USE = 'export function C(c) { return stylex.props(styles.a, c && styles.b); }\n';
const BAIL = 'export function D(x) { return stylex.props(styles.a, x[f()]); }\n';

const cases = {
  'mutated-delete-bail'(compile) {
    return kept(compile, S + BAIL + 'delete styles.c;\n');
  },
  // A member expression that evaluates to a number, string or array adds its keys.
  ...Object.fromEntries(
    [
      ['number-member-bail', 'const ITEMS = [];\n', 'i < ITEMS.length - 1'],
      ['string-member-bail', "const T = {s: 'ab'};\n", 'T.s'],
      ['array-member-bail', 'const T = {a: [1, null]};\n', 'T.a'],
    ].map(([name, decl, read]) => [
      name,
      (compile) =>
        kept(
          compile,
          "const styles = stylex.create({pad: (v) => ({padding: v}), shift: {marginInlineStart: -3}});\n" +
            decl +
            `export function C(i) { return stylex.props([${read} && styles.shift, styles.pad(i)]); }\n`,
          { styleResolution: 'application-order' },
        ),
    ]),
  ),
};

// A name that is only assigned to is not a reference for Babel. `styles++` and `for...in` are.
const writes = {
  'array-rest': '[...styles] = x;',
  'object-shorthand-default': '({styles = 1} = x);',
  'for-of-pattern': 'for ([styles] of x);',
  'for-in': 'for (styles in x);',
  'member-in-pattern': '[styles.c] = x;',
  'default-value-reads': '[a = styles] = x;',
};
for (const [name, stmt] of Object.entries(writes)) {
  cases[`write-${name}`] = (compile) => kept(compile, S + USE + stmt + '\n');
}

// `var styles` declared twice: the first create() is compiled in full and stays.
cases['redeclared-var'] = (compile) =>
  kept(compile, "var styles = stylex.create({x: {color: 'red'}});\nvar styles = stylex.create({y: {color: 'blue'}});\nexport const p = stylex.props(styles.y);\n");

// Babel's MemberExpression visitor skips optional links but not a plain member before the
// first `?.`. So `x.y` in `x.y?.()` is evaluated, fails, and keeps the later nulls.
for (const [name, read] of [
  ['optional-call-member-callee', 'x.y?.()'],
  ['optional-call-deep-callee', 'x.y.z?.()'],
  ['optional-member-object', 'x.y?.z'],
  ['optional-call-optional-callee', 'x?.y()'],
  ['optional-call-on-optional-member', 'x?.y?.({})'],
  ['optional-chain-after-plain-member', 'x.y?.z?.()'],
]) {
  cases[name] = (compile) =>
    kept(compile, `const styles = stylex.create({c: {margin: 0}});\nexport function C(x) { return stylex.props(${read} ?? [styles.c]); }\n`, {
      styleResolution: 'application-order',
    });
}

// Babel's reference scan does not enter props() calls, so a shadowing parameter inside a
// bailed call does not keep the whole object (see js/test/kept-objects.cjs).
for (const [name, fn] of [
  ['shadowing-param-in-bailed-props', 'function f(styles) { return stylex.props(x.y, styles); }'],
  ['shadowing-rest-param-in-bailed-props', 'function f(...styles) { return stylex.props(x.y, ...styles); }'],
]) {
  cases[name] = (compile) =>
    kept(
      compile,
      `const styles = stylex.create({a: {padding: 0}, b: {color: 'red'}});\n${fn}\nexport function G(c) { return stylex.props(c && styles.a, styles.b); }\n`,
      { styleResolution: 'application-order' },
    );
}

// Compare the entire declaration and its neighbours after removing styles.
const red = "stylex.create({a: {color: 'red'}})";
const blue = "stylex.create({b: {color: 'blue'}})";
const both = `const s = ${red}, t = ${blue}; const p = stylex.props(s.a, t.b);`;
for (const [name, code, options] of [
  ['remove-both', both],
  ['remove-both-with-injection', both, { runtimeInjection: true }],
  ['remove-middle', `const x = f(), s = ${red}, t = ${blue}, y = g();`],
  ['remove-either-side', `const s = ${red}, x = f(), t = ${blue};`],
  ['remove-parenthesized', `const s = (${red}), x = 1; const p = stylex.props(s.a);`],
  ['remove-commented', `const s = /* comment */ ${red}, x = 1;`],
  ['remove-typed', `const s: any = ${red}, x = 1;`, { filename: '/app/src/a.ts' }],
  ['asi-before-folded-props', `const n = 1\nconst s = ${red};\nstylex.props(s.a);`],
  ['asi-after-two-removals', `f()\n  const s = ${red};\nconst t = ${blue};\nstylex.attrs(s.a, t.b);`],
  ['asi-before-array', `f()\nconst s = ${red};\nconst t = ${blue};\n[1, 2].map(g);`],
  ['free-temp', 'const reading = _temp(); export const s = stylex.create({bar: n => ({width: n + 1})});'],
  ['free-inject', `export const value = _inject('theme'); export const s = ${red};`, { runtimeInjection: true }],
  ['shadowed-color', 'const color = "blue"; export const c = (p, color) => stylex.props(p, {$$css: true, color});'],
  ['shadowed-key', 'const key = "color"; export const c = (p, key) => stylex.props(p, {$$css: true, [key]: "red"});'],
  ['imported-color', 'import {color} from "./theme"; export const c = p => stylex.props(p, {$$css: true, color});'],
]) {
  cases[name] = (compile) => compile(H + code, options).code;
}

module.exports = cases;
