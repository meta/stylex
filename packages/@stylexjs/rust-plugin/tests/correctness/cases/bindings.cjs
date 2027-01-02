// Exercises both Rust entry points against the original Babel compiler.
const assert = require('node:assert/strict');
const { canonCode } = require('../canon.cjs');

const H = "import * as stylex from '@stylexjs/stylex';\n";
const opts = { filename: '/app/t.stylex.js', unstable_moduleResolution: { type: 'commonJS', rootDir: '/app' } };
const styles = "const s = stylex.create({a: {color: 'red'}});\n";
const cases = {};

function success(name, source, options = {}, header = H) {
  cases[name] = (compile) => {
    const { code, metadata } = compile(header + source, options);
    const js = canonCode(code);
    assert.ok(js, code);
    return { js, rules: metadata.stylex };
  };
}

success('parenthesized-namespace', styles.replace('stylex.', '(stylex).') + 'const p = stylex.props(s.a);');
success('parenthesized-require', "const stylex = (require('@stylexjs/stylex'));\n" + styles + 'const p = stylex.props(s.a);', {}, '');
success('computed-create', "const create = 'create';\n" + styles.replace('.create', '[create]') + 'const p = stylex.props(s.a);');
success('optional-props', styles + 'const f = stylex => stylex?.props(s.a);');
success('optional-method', styles + 'const f = stylex => stylex.props?.(s.a);');
success('optional-create', 'const f = stylex => stylex?.create({a: {width: 2}});');
success('jsx-after-deletion', 'const n = 1\n' + styles + '<div sx={s.a}/>;');
success('directive-before-folded-statement', styles + "function f(){'use strict'\nstylex.props(s.a);}");
success('default-parameter-namespace', 'function C(v=<div sx={foo}/>){var stylex;return v;}');
success('custom-namespace', "import * as theme from '@company/css'; export const old=stylex; export const C=p=><div sx={p}/>;",
  { importSources: [{ from: '@company/css', as: 'stylex' }] }, '');

for (const helper of ['ancestor', 'descendant', 'siblingBefore', 'siblingAfter', 'anySibling']) {
  const values = ['undefined', 'null', 'stylex.env.marker', "{foo:'a',bar:'b'}", "{classNamePrefix:'custom'}", "{$$css:true,foo:'foo'}"];
  const rules = values.map((v, i) => `r${i}:{color:{default:'red',[stylex.when.${helper}(':hover',${v})]:'blue'}}`);
  success('marker-' + helper, `export const s=stylex.create({${rules.join(',')}});`, { classNamePrefix: 'test' });
}

const group = (body) => `export const t = stylex.defineVars({${body}});`;
for (const [name, code, message] of [
  ['helper-cycle', 'const read=x=>x.a;' + group('a:()=>read(t)'), 'a -> a'],
  ['mutual-cycle', 'const read=x=>x.b;' + group('a:()=>read(t), b:()=>t.a'), 'a -> b -> a'],
  ['computed-cycle', group("a:()=>['a'].map(k=>t[k])[0]"), 'a -> a'],
  ['unknown-token', 'const read=x=>x.missing;' + group('a:()=>read(t)'), 'Unknown same-group reference "missing"'],
  ['spread-cycle', 'const values={a:()=>t.a};' + group('...values'), 'a -> a'],
]) {
  cases[name] = (compile) => {
    assert.throws(() => compile(H + code, opts), (e) => e.message.includes(message));
    return message;
  };
}
success('shadowed-token-group', group("a:()=>[{a:'red'}].map(t=>t.a)[0]"), opts);
success('discarded-token-read', group("a:()=>(t.a,'red')"), opts);
success('indirect-valid-token', 'const read=x=>x.b;' + group("a:()=>read(t), b:'red'"), opts);

const content = (expr) => `export const s=stylex.create({a:{content:String(${expr})}});`;
success('regex-unit-length', content("'😀'.replace(stylex.env.re,x=>x.length)"), { env: { re: /./g } });
success('regex-unit-identity', content("'😀'.replace(stylex.env.re,x=>x)"), { env: { re: /./g } });
success('regex-unicode-identity', content("'😀'.replaceAll(stylex.env.re,x=>x)"), { env: { re: /./gu } });
success('host-closure-unit', content('stylex.env.call(x=>x[0]).length'), { env: { call: (f) => f('😀') } });

for (const [name, body] of [
  ['firstThatWorks', "create({a:{color:FN('red','blue')}})"],
  ['keyframes', 'create({a:{animationName:FN({from:{opacity:0},to:{opacity:1}})}})'],
  ['positionTry', 'create({a:{positionTryFallbacks:FN({top:0})}})'],
  ['defaultMarker', "create({a:{[stylex.when.ancestor(':hover',FN())]:{color:'red'}}})"],
  ['types', "defineVars({a:FN.color('red')})"],
  ['when', "create({a:{color:{default:'red',[FN.ancestor(':hover')]:'blue'}}})"],
]) {
  const source = 'export const t=stylex.' + body + ';';
  success('named-alias-' + name, `import {${name}} from '@stylexjs/stylex'; const f=${name};` + source.replace('FN', 'f'), opts);
  success('computed-' + name, source.replace('FN', `stylex['${name}']`), opts);
}
success('when-alias', "const w=stylex.when; export const t=stylex.create({a:{color:{default:'red',[w.ancestor(':hover')]:'blue'}}});", opts);
success('type-method-alias', "const color=stylex.types.color;" + group("a:color('red')"), opts);

module.exports = cases;
