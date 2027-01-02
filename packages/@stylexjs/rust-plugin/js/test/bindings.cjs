#!/usr/bin/env node
'use strict';
// Intentional differences from the original Babel visitor. Compare aliases with direct
// calls and execute shadowing cases against their JavaScript semantics.
const assert = require('node:assert/strict');
const { runInNewContext } = require('node:vm');
const babel = require('@babel/core');
const adapter = require('../babel.js');
const { transformSync } = require('../index.js');
const { canonCode } = require('../../tests/correctness/canon.cjs');

const H = "import * as stylex from '@stylexjs/stylex';\n";
const styles = "const s = stylex.create({a:{color:'red'}});\n";
const tokens = "export const tokens=stylex.defineVars({a:'red'});";
const nested = "export const tokens=stylex.unstable_defineVarsNested({a:{b:'red'}});";
const filename = '/app/t.stylex.js';
const options = { unstable_moduleResolution: { type: 'commonJS', rootDir: '/app' } };

for (const transform of [
  (src, opts) => transformSync(src, { filename, ...opts }),
  (src, opts) => babel.transformSync(src, { filename, babelrc: false, configFile: false, plugins: [[adapter, opts]] }),
]) {
  const compile = (src, env = {}) => transform(H + src, { ...options, env });
  const execute = (src) => {
    const { code } = compile(src);
    return runInNewContext(code.replace(/import [^;]+;/, '') + '\np', { stylex: { props: (v) => v } });
  };

  // Preserve the declarations on both sides so we compare the complete output.
  for (const [api, body] of [
    ['create', "export const s=FN({a:{color:'red'}});"],
    ['props', styles + 'const p=FN(s.a);'],
    ['attrs', styles + 'const p=FN(s.a);'],
    ['defineVars', "export const t=FN({a:'red'});"],
    ['defineConsts', 'export const t=FN({a:2});'],
    ['defineMarker', 'export const t=FN();'],
    ['createTheme', tokens + "export const t=FN(tokens,{a:'blue'});"],
    ['unstable_defineVarsNested', "export const t=FN({a:{b:'red'}});"],
    ['unstable_defineConstsNested', 'export const t=FN({a:{b:2}});'],
    ['unstable_createThemeNested', nested + "export const t=FN(tokens,{a:{b:'blue'}});"],
    ['unstable_conditional', "export const t=stylex.defineVars({a:FN({default:'red'})});"],
    ['keyframes', 'export const t=FN({from:{opacity:0}});'],
    ['positionTry', 'export const t=FN({top:0});'],
    ['viewTransitionClass', 'export const t=FN({group:{opacity:1}});'],
    ['defaultMarker', 'const p=FN();'],
    ['firstThatWorks', "export const s=stylex.create({a:{color:FN('red','blue')}});"],
    ['when.ancestor', "export const s=stylex.create({a:{color:{default:'red',[FN(':hover')]:'blue'}}});"],
    ['types.color', "export const t=stylex.defineVars({a:FN('red')});"],
  ]) {
    const decl = `const sx=stylex;const local=sx.${api};const alias=local;\n`;
    const direct = compile(decl + body.replace('FN', 'stylex.' + api));
    const actual = compile(decl + body.replace('FN', 'alias'));
    assert.ok(canonCode(actual.code), actual.code);
    assert.equal(canonCode(actual.code), canonCode(direct.code), api);
    assert.deepEqual(actual.metadata.stylex, direct.metadata.stylex, api);
    assert.doesNotMatch(actual.code, /\balias\s*\(/);
  }

  const { code } = compile("const {create:make, props:apply}=stylex;const s=make({a:{width:1}});const p=apply(s.a);");
  assert.match(code, /className/);
  assert.doesNotMatch(code, /\b(?:make|apply)\s*\(/);
  assert.equal(execute(styles + 'const f=stylex=>stylex.props(s.a);const p=f({props:()=>42});'), 42);
  assert.equal(execute(styles + 'const f=s=>stylex.props(s.a);const p=f({a:42});'), 42);
  assert.equal(execute(styles + 'const f=stylex=>stylex?.props(s.a);const p=f(null);'), undefined);
  assert.equal(execute("const k='create';const f=k=>stylex[k]();const p=f('props');"), undefined);
  assert.equal(execute("let make=stylex.create; make=()=>42; const p=make({a:{color:'red'}});"), 42);
  assert.equal(execute("const c=(other,color)=>stylex.props({$$css:true,color:`${color}`},other);const p=c(null,'red').color;"), 'red');
  assert.equal(execute("const c=(other,key)=>stylex.props({$$css:true,['col'+key]:'red'},other);const p=c(null,'or').color;"), 'red');

  // The original fuzzer accidentally shadowed the named import with a rest object.
  // A call through that binding must still throw, even with zero arguments.
  const named = "import { props } from '@stylexjs/stylex';";
  const local = transform(named + 'function f({...props}) { return props(); } f({});', options);
  assert.throws(() => runInNewContext(local.code.replace(/import [^;]+;/, '')), /props is not a function/);
  const param = transform(named + 'function f(props) { return props(); } f(() => 42);', options);
  assert.equal(runInNewContext(param.code.replace(/import [^;]+;/, '')), 42);

  const shadowed = transform("const require=()=>({props:()=>42});const sx=require('@stylexjs/stylex');sx.props();", options);
  assert.equal(runInNewContext(shadowed.code), 42);
  const typed = compile("const {types:{color:c}}=stylex;export const tokens=stylex.defineVars({a:c('red')});");
  assert.match(typed.metadata.stylex[0][1].ltr, /<color>/);
  const envAlias = compile("const {env:e}=stylex;export const s=stylex.create({a:{width:e.w}});", { w: 2 });
  assert.match(envAlias.metadata.stylex[0][1].ltr, /width:2px/);

  const css = (src) => compile(src).metadata.stylex.map((rule) => rule[1].ltr).join('');
  assert.match(css("const color='red',read=()=>color;export const s=stylex.create({a:{color:['blue'].map(color=>read())[0]}});"), /color:red/);
  assert.match(css("export const t=stylex.defineVars({a:()=>'red' ?? t.a});"), /:red;/);
  assert.throws(() => compile('const read=()=>t.a;export const t=stylex.defineVars({a:()=>[1].map(t=>read())[0]});'), /a -> a/);

  const read = 'export const s=stylex.create({a:{width:stylex.env.f(3)}});';
  const f = function () { return this.width; };
  const first = { width: 1, f };
  const receiverError = /compile-time functions must be pure and cannot use `this`/;
  assert.throws(() => compile(read, first), receiverError);
  first.width = 2;
  assert.throws(() => compile(read, { width: 1, f }), receiverError);
  const mutable = { width: 1, f() { return ++this.width; } };
  assert.throws(() => compile(read, mutable), receiverError);
  assert.equal(mutable.width, 1);
  const ok = compile(read, { f(n) { return n * 2; }, unused: f });
  assert.match(ok.metadata.stylex[0][1].ltr, /width:6px/);
  assert.doesNotThrow(() => compile(read, { f: () => 'this'.length }));
  assert.doesNotThrow(() => compile(read, { f: n => ({this:n}).this }));
  assert.throws(() => compile(read, { f: () => this.width }), receiverError);
}
console.log('bindings: ok');
