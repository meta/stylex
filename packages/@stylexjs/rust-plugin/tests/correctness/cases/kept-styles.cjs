// Babel keeps a namespace read outside a compiled `props()` call, and the null values of one
// that a bailed `props()` call cannot evaluate.

const assert = require('node:assert/strict');
const { runInNewContext } = require('node:vm');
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

// Keep bindings written by surviving assignments, including destructuring.
const writes = {
  simple: 'styles = x;',
  logical: 'styles ||= x;',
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

// A shadowing parameter inside a runtime call does not reference the styles object.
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

// Execute the result as well as comparing it. Both compilers used to drop the
// declaration while copying the condition that still read it.
const twoStyles = "const s = stylex.create({a:{color:'red'}, b:{width:2}});\n";
for (const [name, source, namespaces] of [
  ['ternary', 'stylex.props(x(s.b) ? s.a : s.b)', 'b'],
  ['nested-merge', 'stylex.props(x(stylex.props(s.b)) ? s.a : s.b)', 'b'],
  ['logical', 'stylex.props(x(s.b) && s.a)', 'b'],
  ['attrs', 'stylex.attrs(x(s.b) ? s.a : s.b)', 'b'],
  ['legacy', 'stylex(x(s.b) ? s.a : s.b)', 'b'],
  ['array', 'stylex.props([x(s.b) ? s.a : s.b])', 'b'],
  ['bare', 'stylex.props(x(s) ? s.a : s.b)', 'ab'],
  ['computed', 'stylex.props(x(s[key]) ? s.a : s.b)', 'ab'],
  ['key-read', 'stylex.props(x(map[s.b]) ? s.a : s.b)', 'b'],
  ['closure', 'stylex.props(x([0].map(() => s.b)[0]) ? s.a : s.b)', 'b'],
  ['shadow', 'stylex.props(x([1].map(s => s)[0]) ? s.a : s.b)', ''],
  ['folded', 'stylex.props(x(1) ? s.a : s.b)', ''],
]) {
  cases['condition-' + name] = (compile) => {
    const { code } = compile(H + twoStyles + 'const p = ' + source + ';');
    assert.doesNotMatch(code, /\bconst p\s*=\s*stylex(?:\.props|\.attrs)?\s*\(/);
    if (!namespaces) assert.doesNotMatch(code, /const s\s*=/);
    const suffix = namespaces ? 'Object.keys(s).join("")' : '""';
    const [keys, selected] = runInNewContext(code.replace(/import [^;]+;/, '') + `\n[${suffix}, p.className ?? p.class ?? p]`, {
      x: () => true, key: 'b', map: {}, stylex: require('@stylexjs/stylex'),
    });
    assert.equal(keys, namespaces);
    assert.equal(selected, 'x1e2nbdu');
    return code;
  };
}

for (const [name, compiled] of [
  ['template-value', '{ $$css: true, color: `${color}` }'],
  ['template-key', '{ $$css: true, [`col${key}`]: "red" }'],
  ['computed-key', "{ $$css: true, ['col' + key]: 'red' }"],
]) {
  cases['local-' + name] = (compile) => {
    const { code } = compile(H + `const f = (p, color, key) => stylex.props(p, ${compiled});`);
    const result = runInNewContext(code.replace(/import [^;]+;/, '') + "\n[f(null, 'red', 'or'), f(null, 'blue', 'or')].join(',')", {
      stylex: { props: (_, obj) => obj.color },
    });
    assert.equal(result, name === 'template-value' ? 'red,blue' : 'red,red');
    return code;
  };
}

// Babel keeps the runtime spread. Rust can fold it here because s has no other uses.
cases['local-spread'] = (compile) => {
  const { code } = compile(H + twoStyles + 'const p = stylex.props(...Object.values(s));');
  const result = runInNewContext(code.replace(/import [^;]+;/, '') + '\np.className', {
    stylex: require('@stylexjs/stylex'),
  });
  assert.equal(result.split(' ').length, 2);
  return result;
};

// Compare the entire declaration and its neighbours after removing styles.
const red = "stylex.create({a: {color: 'red'}})";
const blue = "stylex.create({b: {color: 'blue'}})";
const both = `const s = ${red}, t = ${blue}; const p = stylex.props(s.a, t.b);`;
for (const [name, code, options] of [
  ['jsx-condition', twoStyles + 'const el = <div sx={x(s.b) ? s.a : s.b}/>;'],
  ['jsx-spread-condition', twoStyles + 'const el = <div {...stylex.props(x(s.b) && s.a)}/>;'],
  ['optional-style', twoStyles + 'const p = stylex.props(s?.a, other);'],
  ['nested-style', twoStyles + 'const p = stylex.props(s.a.b, other);'],
  ['runtime-spread', twoStyles + 'const p = stylex.props(other, ...Object.values(s));'],
  ['runtime-bare', twoStyles + 'const p = stylex.props(other, flag ? s : null);'],
  ['non-null-assertion', twoStyles + 'const p = stylex.props(s!.a);', { filename: '/app/src/a.ts' }],
  ['static-template', 'const f = p => stylex.props(p, {$$css:true, color:`red`});'],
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
