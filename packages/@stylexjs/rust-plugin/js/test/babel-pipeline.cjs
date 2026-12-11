#!/usr/bin/env node
'use strict';
// js/babel.js with other plugins in its pass, as in Next.js (next/babel): the code means what
// @stylexjs/babel-plugin's does (comments and layout aside), or what it does with the Babel
// plugin run first, in a pass of its own. js/babel.js applies StyleX's edits at Program enter,
// where Babel's plugin folds props at Program exit, after the JSX transform. TypeScript's import
// elision still sees the source's references at Program enter.
//   node js/test/babel-pipeline.cjs     (from any directory)
const assert = require('node:assert');
const path = require('node:path');

const pluginRoot = path.resolve(__dirname, '../../../../../packages/@stylexjs/babel-plugin');
const req = (m) => require(require.resolve(m, { paths: [pluginRoot] }));
const babel = req('@babel/core');
const realMod = require(path.join(pluginRoot, 'lib/index.js'));
const real = realMod.default ?? realMod;
const adapter = require('../babel.js');
const { canonCode } = require('../../tests/correctness/canon.cjs');
const { stylexFirst } = require('../../tests/correctness/first.cjs');

// The Babel the cases call: @babel/core, or the Babel plugin first in a pass of its own.
let B = babel;
function same(run, name) {
  const actual = run(adapter);
  const expected = run(real);
  if (actual === expected) return;
  B = stylexFirst(babel, real);
  let first;
  try {
    first = run(real);
  } finally {
    B = babel;
  }
  const c = canonCode(actual);
  if (c != null && (c === canonCode(expected) || c === canonCode(first))) return;
  assert.strictEqual(actual, expected, name);
}

const jsx = `import * as stylex from "@stylexjs/stylex";
const styles = stylex.create({ a: { color: "red" }, b: { padding: 1 } });
export function C({ x }) {
  return <div {...stylex.props(styles.a)} id="q"><span sx={styles.b}>hi</span><i sx={null} />
    <p {...{ title: "t" }} {...stylex.props(x && styles.a)} /></div>;
}`;
const tokens = `import * as stylex from '@stylexjs/stylex';
import { vars } from './vars.stylex';
export const marker = stylex.defineMarker();
const styles = stylex.create({ a: { color: vars.c } });
export const p = stylex.props(styles.a);`;

function run(plugin, code, filename, plugins) {
  return B.transformSync(code, {
    babelrc: false,
    configFile: false,
    filename,
    parserOpts: { plugins: filename.endsWith('.ts') ? ['typescript'] : ['jsx'] },
    plugins: [[plugin, { unstable_moduleResolution: { type: 'haste' } }], ...plugins],
  }).code;
}

const cases = [
  ['alone', jsx, '/app/c.js', []],
  ['jsx + object spread', jsx, '/app/c.js', [[req('@babel/plugin-transform-react-jsx'), { runtime: 'automatic' }], req('@babel/plugin-transform-object-rest-spread')]],
  ['typescript import elision', tokens, '/app/t.stylex.ts', [req('@babel/plugin-transform-typescript')]],
];
for (const [name, code, filename, plugins] of cases) {
  same((p) => run(p, code, filename, plugins), name);
}

// Option diagnostics are logged for every file, also when the file then throws (fuzz3: an
// invalid option and a create() Babel rejects printed nothing).
function logged(plugin, code) {
  const lines = [];
  const saved = [console.error, console.warn];
  console.error = console.warn = (...a) => lines.push(a.map(String).join(' '));
  let error = null;
  try {
    B.transformSync(code, { babelrc: false, configFile: false, filename: '/app/w.js', plugins: [[plugin, { dev: 1, styleResolution: 'x' }]] });
  } catch (e) {
    error = String(e.message).split('\n')[0];
  } finally {
    [console.error, console.warn] = saved;
  }
  return { lines, error };
}
const warnCases = [
  ['file that throws', "import * as stylex from '@stylexjs/stylex';\nstylex.create();\n"],
  ['file that compiles', "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({ a: { color: 'red' } });\n"],
];
for (const [name, code] of warnCases) {
  const a = logged(real, code);
  assert.ok(a.lines.length > 0, `Babel logs option errors (${name})`);
  assert.deepStrictEqual(logged(adapter, code), a, `option errors: ${name}`);
}
console.log(`ok ${cases.length + warnCases.length} cases`);

// With babel-plugin-syntax-hermes-parser (a parserOverride), a Flow file with component syntax
// and explicit call type arguments (`useState<?string>(null)`) compiles: Babel parses it as
// Flow throughout, so reading the compiled text back must too.
{
  const hermes = req('babel-plugin-syntax-hermes-parser');
  const code = "/**\n * @flow strict\n */\nimport stylex from '@stylexjs/stylex';\nconst styles = stylex.create({ a: { color: 'red' } });\ncomponent C() {\n  const [a, b] = useState<?string>(null);\n  return <div {...stylex.props(styles.a)} />;\n}\n";
  const run2 = (plugin) => B.transformSync(code, { babelrc: false, configFile: false, filename: '/app/h.js', plugins: [hermes, [plugin, {}]] }).code;
  same((p) => run2(p), 'hermes component with call type arguments');
  // flow-strip-types in the pass adds its own `flow` parser plugin, without `all`
  const strip = req('@babel/plugin-transform-flow-strip-types');
  const run3 = (plugin) => B.transformSync(code, { babelrc: false, configFile: false, filename: '/app/h.js', plugins: [hermes, [plugin, {}], strip] }).code;
  same((p) => run3(p), 'hermes component with call type arguments, flow-strip-types');
}
console.log('ok hermes call type arguments');

// An annotated catch parameter (hermes-parser reads it, Babel's Flow plugin does not).
{
  const hermes = req('babel-plugin-syntax-hermes-parser');
  const strip = req('@babel/plugin-transform-flow-strip-types');
  const code = "/**\n * @flow\n */\nimport stylex from '@stylexjs/stylex';\nconst styles = stylex.create({ a: { color: 'red' } });\ncomponent C() {\n  try {\n    f();\n  } catch (e: mixed) {\n    g(e);\n  }\n  return <div {...stylex.props(styles.a)} />;\n}\n";
  const run4 = (plugin) => B.transformSync(code, { babelrc: false, configFile: false, filename: '/app/c.js', plugins: [hermes, [plugin, {}], strip] }).code;
  same((p) => run4(p), 'hermes annotated catch parameter');
}
console.log('ok hermes annotated catch parameter');

// The same with flow-strip-types, which drops the @flow comment, and call type arguments.
{
  const hermes = req('babel-plugin-syntax-hermes-parser');
  const strip = req('@babel/plugin-transform-flow-strip-types');
  const code = "/**\n * @flow\n */\nimport stylex from '@stylexjs/stylex';\nconst styles = stylex.create({ a: { color: 'red' } });\ncomponent C() {\n  const [a, b] = useState<?string>(null);\n  try {\n    f();\n  } catch (e: mixed) {\n    g(e);\n  }\n  return <div {...stylex.props(styles.a)} />;\n}\n";
  const run5 = (plugin) => B.transformSync(code, { babelrc: false, configFile: false, filename: '/app/c.js', plugins: [hermes, [plugin, {}], strip] }).code;
  same((p) => run5(p), 'hermes annotated catch parameter and call type arguments, flow-strip-types');
}
console.log('ok hermes annotated catch parameter, call type arguments');

// Call type arguments that also read as comparisons (`f<T>(x)` is `f < T > x` in plain
// JavaScript) stay type arguments when the compiled text is read back.
{
  const hermes = req('babel-plugin-syntax-hermes-parser');
  const strip = req('@babel/plugin-transform-flow-strip-types');
  const code = "/**\n * @flow\n */\nimport stylex from '@stylexjs/stylex';\nconst styles = stylex.create({ a: { color: 'red' } });\ncomponent C() {\n  const [a, b] = useState<string>(x);\n  return <div {...stylex.props(styles.a)} />;\n}\n";
  const jsx = req('@babel/plugin-transform-react-jsx');
  for (const plugins of [[strip, [jsx, { runtime: 'automatic' }]], [strip], []]) {
    const run6 = (plugin) => B.transformSync(code, { babelrc: false, configFile: false, filename: '/app/c.js', plugins: [hermes, [plugin, {}], ...plugins] }).code;
    same((p) => run6(p), `hermes call type arguments read as comparisons (${plugins.length} more)`);
  }
}
console.log('ok hermes call type arguments that read as comparisons');

// hermes-parser reads a file whose only imports are type imports as a script under
// `sourceType: 'unambiguous'` (react-strict-dom's types/styles.js).
{
  const hermes = req('babel-plugin-syntax-hermes-parser');
  const strip = req('@babel/plugin-transform-flow-strip-types');
  const code = "/**\n * @flow strict\n */\nimport type {StyleXStyles} from '@stylexjs/stylex';\nimport typeof * as TStyleX from '@stylexjs/stylex';\nexport type S = StyleXStyles<>;\nexport type P = TStyleX['props'];\n";
  const run7 = (plugin) => B.transformSync(code, { babelrc: false, configFile: false, filename: '/app/s.js', sourceType: 'unambiguous', plugins: [hermes, [plugin, {}], strip] }).code;
  same((p) => run7(p), 'hermes script with only type imports');
}
console.log('ok hermes script with only type imports');

// A removed create() right before `export default component C(ref)`: hermes-parser lowers the
// component to a forwardRef wrapper, and the removal must keep `export default`.
{
  const hermes = req('babel-plugin-syntax-hermes-parser');
  const code = "/**\n * @flow\n */\nimport * as React from 'react';\nimport * as stylex from '@stylexjs/stylex';\nconst styles = stylex.create({a: {color: 'red'}});\nexport default component Drawer(ref: React.RefSetter<HTMLDivElement>, label: string) {\n  return <div ref={ref} {...stylex.props(styles.a)}>{label}</div>;\n}\n";
  const run8 = (plugin) => B.transformSync(code, { babelrc: false, configFile: false, filename: '/app/d.js', plugins: [hermes, [plugin, {}]] }).code;
  same((p) => run8(p), 'hermes export default component with a ref');
}
console.log('ok hermes export default component with a ref');

// An edit inside a `match` in such a component goes through a reparse of its statements, whose
// generated names share the component's range (`Drawer`, `Drawer_withRef`).
{
  const hermes = req('babel-plugin-syntax-hermes-parser');
  const code = "/**\n * @flow\n */\nimport * as React from 'react';\nimport * as stylex from '@stylexjs/stylex';\nconst styles = stylex.create({b: {color: 'blue'}});\nexport default component Drawer(ref: React.RefSetter<HTMLDivElement>, busy: boolean) {\n  return (\n    <Header\n      ref={ref}\n      right={\n        match (busy) {\n          true => <div {...stylex.props(styles.b)} />,\n          false => null,\n        }\n      }\n    />\n  );\n}\n";
  const run10 = (plugin) => B.transformSync(code, { babelrc: false, configFile: false, filename: '/app/f.js', plugins: [hermes, [plugin, {}]] }).code;
  same((p) => run10(p), 'hermes match in a component with a ref');
}
console.log('ok hermes match in a component with a ref');

// A create() inside `export component C(ref)`: its hoisted object goes before the whole lowered
// component, not between `export` and the component, and the JSX keeps its source line.
{
  const hermes = req('babel-plugin-syntax-hermes-parser');
  const strip = req('@babel/plugin-transform-flow-strip-types');
  const jsxDev = req('@babel/plugin-transform-react-jsx-development');
  const code = "/**\n * @flow\n */\nimport * as React from 'react';\nimport * as stylex from '@stylexjs/stylex';\nexport component Box(ref: React.RefSetter<HTMLDivElement>) {\n  const styles = stylex.create({a: {color: 'red'}});\n  return <div ref={ref} {...stylex.props(styles.a)} />;\n}\n";
  const run11 = (plugin) => B.transformSync(code, { babelrc: false, configFile: false, filename: '/app/g.js', plugins: [hermes, [plugin, {}], strip, jsxDev] }).code;
  const out = run11(adapter);
  const line = (c) => /lineNumber: (\d+)/.exec(c)[1];
  assert(/export \{\s*Box\s*\}/.test(out) && !/export const _styles/.test(out), out);
  assert.strictEqual(line(out), line(run11(real)), 'JSX source line under a lowered component');
}
console.log('ok hermes nested create in export component with a ref');

// A props() call that uses a private method: the JSX development transform still finds the
// element's source position (the snippet with `this.#on()` is parsed outside its class).
{
  const jsxDev = req('@babel/plugin-transform-react-jsx-development');
  const code = "import * as stylex from '@stylexjs/stylex';\nconst styles = stylex.create({a: {color: 'red'}, b: {color: 'blue'}});\nexport class C {\n  #on() {\n    return true;\n  }\n  render() {\n    return (\n      <div {...stylex.props(styles.a, this.#on() && styles.b)} id=\"x\">\n        <span />\n      </div>\n    );\n  }\n}\n";
  const run9 = (plugin) => B.transformSync(code, { babelrc: false, configFile: false, filename: '/app/e.js', parserOpts: { plugins: ['jsx'] }, plugins: [[plugin, {}], jsxDev] }).code;
  same((p) => run9(p), 'private method in props() with the JSX development transform');
}
console.log('ok private method in props() with the JSX development transform');

// A Flow file (the flow parser plugin, an @flow comment first) whose compiled text gains an import
// above that comment (sx): call type arguments stay type arguments when it is read back.
{
  const code = "// @flow\nexport function C() {\n  const [a, b] = useState<string>(x);\n  const m = new Map<string, number>();\n  return <span sx={[]} />;\n}\n";
  const run7 = (plugin) => B.transformSync(code, { babelrc: false, configFile: false, filename: '/app/f.js', parserOpts: { plugins: ['jsx', 'flow'] }, plugins: [[plugin, {}]] }).code;
  same((p) => run7(p), '@flow file with call type arguments and an added import');
}
console.log('ok @flow call type arguments with an added import');

// An error in a reprint (hermes-parser lowers component syntax) keeps its position in the file
// when the reprint has Flow only hermes-parser reads (an annotated catch parameter). fuzz3 tx-2
// case 569, comments dropped.
{
  const hermes = req('babel-plugin-syntax-hermes-parser');
  const code = "import { \nattrs as attrs_, create, props as props_\n} from '@stylexjs/stylex';\nconst styles\n=  create( { \n\"active\" \n:{\nborderRadius:\n`${8}px`,\n  'borderWidth' : \n'50%',\npadding:12.5,},dyn:(size)  =>({\n  width:size, color: 'var(--x)'}),\n'my-ns'\n:{  'height':\nC1, borderColor  :{\ndefault:\n\"transparent\",\":hover\": 'blue',[consts.wide]: 'transparent' },\nborderWidth :  `${4}px`}\n} ); \nexport function Comp0(props: any) {\n  return (\n    <>\n    <div {...(props_(styles.dyn(size)))}\n  {...(active ? props_(styles['my-ns']) : {})}>\n</div>\n  </>\n  );\n}\nexport component Comp1(active?: boolean, isDark?: boolean, size?: number, label?: string, ...rest: Props) {\n  try {\n  } catch (e: mixed) {\n  }\n  return (\n    <>\n    <Button \n  { ...props_( \nstyles.dyn(props.w))}  {...attrs_( styles.dyn(props.w)  )} sx={!active || styles['my-ns']}>\n</Button>\n  </>\n  );\n}\nconst C1 = ('oklch(0.7 0.1 200)': string);\n";
  const options = { unstable_moduleResolution: { type: 'commonJS' }, classNamePrefix: 'app-', styleResolution: 'application-order' };
  const where = (plugin) => {
    try {
      B.transformSync(code, { babelrc: false, configFile: false, filename: '/app/src/components/App.js', plugins: [hermes, [plugin, options]] });
      return 'no error';
    } catch (e) {
      // the code frame's marked line
      return `${String(e.message).split('\n')[0].replace(/^[^:]*: /, '')} at ${(/^>\s*(\d+)\s*\|/m.exec(String(e.message)) ?? [])[1] ?? 'no line'}`;
    }
  };
  same((p) => where(p), 'error position in a hermes reprint with an annotated catch parameter');
}
console.log('ok error position in a hermes reprint');

// hermes-parser leaves a comment inside a style value unattached, so Babel prints none in the
// compiled arrow. The compiler copies the value's text, comment included, once per use: those
// copies go too, directly and in a reprint (component syntax).
{
  const hermes = req('babel-plugin-syntax-hermes-parser');
  const base = 'import * as stylex from "@stylexjs/stylex";\nexport const s = stylex.create({ b: (w) => ({ width: /* c */ w }), d: (h) => ({ height: h /* e */ }) });\n';
  const run8 = (plugin, code) => B.transformSync(code, { babelrc: false, configFile: false, filename: '/app/s.js', plugins: [hermes, [plugin, {}]] }).code;
  for (const code of [base, `${base}export component C() {\n  return <div {...stylex.props(s.b(1))} />;\n}\n`]) {
    same((p) => run8(p, code), 'hermes comment inside a dynamic style value');
  }
}
console.log('ok hermes comment inside a dynamic style value');

// TypeScript elides an import used only in types (`interface P extends B`). The stand-in that
// keeps imports the source referenced must not count type references.
{
  const ts = req('@babel/preset-typescript');
  const code = "import * as stylex from '@stylexjs/stylex';\nimport { B } from './shared';\nexport interface P extends B {}\nexport type Q = typeof B;\nexport const x = 1;\nconst styles = stylex.create({ a: { color: 'red' } });\n";
  const run9 = (plugin) => B.transformSync(code, { babelrc: false, configFile: false, filename: '/app/t.tsx', presets: [[ts, { isTSX: true, allExtensions: true }]], plugins: [[plugin, {}]] }).code;
  same((p) => run9(p), 'an import used only in types is elided');
}
console.log('ok type-only import elision');

// A .tsx file whose shared parser options lose `jsx` after Babel parsed it (the StyleX PostCSS
// plugin reuses one babelConfig for concurrent transforms, and preset-typescript removes `jsx`
// from that shared array for each .ts file): reading the compiled text back still reads JSX.
{
  const code = "import * as stylex from '@stylexjs/stylex';\nconst styles = stylex.create({ a: { color: 'red' } });\nexport default function C() {\n  return <div {...stylex.props(styles.a)} />;\n}\n";
  const dropJsx = () => ({ pre(file) { const p = file.opts.parserOpts.plugins; const i = p.indexOf('jsx'); if (i >= 0) p.splice(i, 1); } });
  const run10 = (plugin) => B.transformSync(code, { babelrc: false, configFile: false, filename: '/app/c.tsx', parserOpts: { plugins: ['typescript', 'jsx'] }, plugins: [[plugin, {}], dropJsx] }).code;
  same((p) => run10(p), '.tsx read back after jsx left the shared parser options');
}
console.log('ok .tsx read back without jsx in the parser options');
