'use strict';
// Evaluator cases, compiled by the Babel plugin (record.cjs) and oxs (eval_babel.rs) to match.
//
// mode 'consts': `export const c = stylex.defineConsts({ v: <expr> })`. constVal shows the raw value.
// mode 'create': `export const styles = stylex.create({ a: { <prop>: <expr> } })`. Errors carry
//                Babel's deopt reason and code frame.
// mode 'raw':    `code` is the whole file.
// `pre` goes between the import and the call.

const IMPORT = "import * as stylex from '@stylexjs/stylex';";
const FILENAME = '/project/oxs-eval/src/x.stylex.js';
const BASE_OPTIONS = { unstable_moduleResolution: { type: 'commonJS', rootDir: '/project/oxs-eval' } };

function compose(c) {
  const pre = c.pre ? c.pre + '\n' : '';
  let code;
  if (c.mode === 'raw') code = c.code;
  else if (c.mode === 'create')
    code = `${IMPORT}\n${pre}export const styles = stylex.create({ a: { ${c.prop || 'color'}: ${c.expr} } });\n`;
  else code = `${IMPORT}\n${pre}export const c = stylex.defineConsts({ v: ${c.expr} });\n`;
  const dir = __dirname;
  const sub = (v) => (typeof v === 'string' ? v.split('{{DIR}}').join(dir) : v);
  const options = JSON.parse(JSON.stringify({ ...BASE_OPTIONS, ...(c.options || {}) }), (_k, v) => sub(v));
  for (const [k, v] of Object.entries(c.options || {})) if (typeof v === 'function' || (v && typeof v === 'object' && Object.values(v).some((x) => typeof x === 'function'))) options[k] = v;
  return { code, options, filename: sub(c.filename || FILENAME) };
}

const cases = [];
const add = (id, mode, expr, extra = {}) => cases.push({ id, mode, expr, ...extra });
const consts = (id, expr, extra) => add(id, 'consts', expr, extra);
const create = (id, expr, extra) => add(id, 'create', expr, extra);

consts('lit/num-tofixed', '(1.005).toFixed(2)');
consts('lit/bigint', '10n');
consts('lit/regex', '/a/');

consts('tpl/null', '`${null}-${undefined}`');
consts('tpl/raw', 'String.raw`a\\nb${1}`');

consts('un/plus-null', '+null');
consts('un/tilde', '~5.7');
consts('un/typeof-null', 'typeof null');
consts('un/typeof-fn', 'typeof (() => 1)');

consts('bin/lt-str', "'10' < '9'");
consts('bin/le-null', 'null <= 0');
consts('bin/loose-eq-null', 'String(null == undefined)');
consts('bin/and', '6 & 3');
consts('bin/xor', '6 ^ 3');
consts('bin/shl', '1 << 31');
consts('bin/shr', '-16 >> 2');
consts('bin/ushr', '-16 >>> 2');
consts('bin/in-obj', "String('a' in {a: 1})");
consts('bin/in-arr', 'String(0 in [5])');
create('bin/in-num', "'a' in 5");

// Babel evaluates both sides of logical operators.
consts('log/or-right', "'' || 'b'");
consts('log/coalesce-str', "'a' ?? 'b'");
create('log/coalesce-zero', "0 ?? 'red'");
create('log/or-both-falsy-unknown', "'' || nope");

consts('seq/last', "(nope, 'b')");

consts('obj/spread-str', "{...'ab'}");
consts('obj/spread-null', '{...null, a: 1}');
consts('obj/spread-arr', '{...[7, 8]}');
create('obj/method', 'x.m', { pre: 'const x = { m() { return 1; } };' });
create('arr/hole', '[1, , 2][0]');
create('arr/spread', '[...[1, 2]][0]');

create('mem/proto', "({}).constructor");
create('mem/proto-computed', "({})['__proto__']");
create('mem/of-undefined', 'x.y.z', { pre: 'const x = {};' });

create('id/shadow-undefined', 'undefined', { pre: 'const undefined = 1;' });
create('id/this', 'this');

consts('call/math-floor', 'Math.floor(-1.5)');
consts('call/math-pow', 'Math.pow(2, 8)');
consts('call/math-sqrt', 'Math.sqrt(2)');
consts('call/math-sign', 'Math.sign(-3)');
consts('call/math-trunc', 'Math.trunc(-4.7)');
consts('call/math-cbrt', 'Math.cbrt(27)');
consts('call/math-clz32', 'Math.clz32(1)');
consts('call/math-imul', 'Math.imul(3, 4)');
consts('call/number-parsefloat', "Number.parseFloat('3.5px')");
consts('call/number-isinteger', 'String(Number.isInteger(5))');
consts('call/object-values', 'Object.values({a: 1, b: 2})');
consts('call/object-entries', 'Object.entries({a: 1})');
consts('call/object-fromentries', "Object.fromEntries([['a', 1], ['b', 2]])");
consts('call/array-isarray', 'String(Array.isArray([]))');
consts('call/array-of', 'Array.of(1, 2)');
consts('call/array-from', "Array.from('ab')");
consts('call/str-slice', "'abcdef'.slice(1, -1)");
consts('call/str-replaceall', "'a-b-c'.replaceAll('-', '+')");
consts('call/str-padstart', "'5'.padStart(3, '0')");
consts('call/str-trim', "'  x '.trim()");
consts('call/str-includes', "String('abc'.includes('b'))");
consts('call/str-concat', "'a'.concat(1, 'b')");
consts('call/str-indexof', "'abcb'.lastIndexOf('b')");
consts('call/str-at', "'abc'.at(-1)");
consts('call/arr-filter', '[1, 2, 3].filter((x) => x > 1)');
consts('call/arr-includes', 'String([1, 2].includes(2))');
consts('call/arr-indexof', '[1, 2].indexOf(2)');
consts('call/arr-slice', '[1, 2, 3].slice(1)');
consts('call/arr-concat', '[1].concat([2], 3)');
consts('call/arr-reduce', '[1, 2, 3].reduce((a, b) => a + b, 0)');
consts('call/arr-tostring', '[1, [2, 3]].toString()');
consts('call/obj-tostring', "({}).toString()");
create('call/function-expr', 'f(1)', { pre: 'const f = function (x) { return x; };' });
create('call/not-callable', 'x()', { pre: 'const x = 5;' });
create('call/new', 'new String("a")');
create('call/constructor-chain', "''.constructor('x')");
create('call/computed-callee', "x['f'](1)", { pre: 'const x = { f: (a) => a };' });

consts('ts/satisfies', "'red' satisfies string", { ts: true });
create('ts/non-null', "c1!", { ts: true, pre: "const c1 = 'red';" });

create('scope/function-param-default', 'f(1)', { pre: 'const f = (x = 2) => x;' });
create('scope/catch-param', '', {
  mode: 'raw',
  code: `${IMPORT}\ntry {} catch (e) {\n  stylex.create({ a: { color: e } });\n}\n`,
});

consts('mem/arr-neg', "String([1, 2][-1])");
consts('mem/num-prop', 'String((5).x)');
// Hashes depend on the file path relative to rootDir, so root it here.
const VARS = { unstable_moduleResolution: { type: 'commonJS', rootDir: '{{DIR}}' } };
create('vars/proxy-template', '`${tokens}`', {
  filename: '{{DIR}}/fixtures/app.js',
  pre: "import { tokens } from './vars.stylex';",
  options: VARS,
});
const CROSS = { unstable_moduleResolution: { type: 'experimental_crossFileParsing', rootDir: '{{DIR}}' } };
create('cross/const', 'brand', { filename: '{{DIR}}/fixtures/app.js', pre: "import { brand } from './consts.stylex';", options: CROSS });
create('cross/member', 'sizes.large', { prop: 'width', filename: '{{DIR}}/fixtures/app.js', pre: "import { sizes } from './consts.stylex';", options: CROSS });
create('cross/unresolved', 'x', { filename: '{{DIR}}/fixtures/app.js', pre: "import { x } from './nothere.stylex';", options: CROSS });

consts('more/eq-arr-str', "String([1] == '1')");
consts('more/eq-null-zero', 'String(null == 0)');
consts('more/eq-bool-str', "String(true == '1')");
consts('more/ge-nan', 'String(NaN >= NaN)');
consts('more/typeof-str', "typeof ''");
consts('more/math-min-nan', 'String(Math.min(1, NaN))');
consts('more/math-abs-neg', 'Math.abs(-7.5)');
consts('more/math-atan2', 'Math.atan2(1, 1)');
consts('more/math-fround', 'Math.fround(5.5)');
consts('more/math-log10', 'Math.log10(1000)');
consts('more/number-isnan-str', "String(Number.isNaN('x'))");
consts('more/string-fromcodepoint', 'String.fromCodePoint(9731)');
consts('more/object-keys-arr', "Object.keys(['a', 'b']).join('|')");
consts('more/object-hasown', "String(Object.hasOwn({a: 1}, 'a'))");
consts('more/object-is', 'String(Object.is(-0, 0))');
consts('more/array-from-len', 'Array.from({length: 3}, (_, i) => i * 2).join()');
consts('more/str-split-limit', "'a,b,c'.split(',', 2).join('|')");
consts('more/str-substring-swap', "'abcdef'.substring(4, 1)");
consts('more/str-substr', "'abcdef'.substr(-3, 2)");
consts('more/str-codepointat', "'abc'.codePointAt(0)");
consts('more/str-padend', "'5'.padEnd(4, 'ab')");
consts('more/str-endswith', "String('abc'.endsWith('bc'))");
consts('more/str-lower', "'ABC'.toLowerCase()");
consts('more/str-replace-dollar', "'a-b'.replace('-', '$&$&')");
consts('more/num-tofixed-round', '(n).toFixed(1)', { pre: 'const n = 2.45;' });
consts('more/num-toprecision', 'n.toPrecision(3)', { pre: 'const n = 123.456;' });
consts('more/arr-find', '[1, 2, 3].find((x) => x > 1)');
consts('more/arr-some', 'String([1, 2].some((x) => x > 1))');
consts('more/arr-every', 'String([1, 2].every((x) => x > 1))');
consts('more/arr-findindex', '[1, 2, 3].findIndex((x) => x === 3)');
consts('more/arr-flat', '[1, [2, [3]]].flat().length');
consts('more/arr-flatmap', '[1, 2].flatMap((x) => [x, x]).join()');
consts('more/arr-reverse', '[1, 2, 3].reverse().join()');
consts('more/arr-sort', '[3, 1, 10].sort().join()');
consts('more/arr-at', '[1, 2, 3].at(-1)');
consts('more/arr-lastindexof', '[1, 2, 1].lastIndexOf(1)');
consts('more/arr-reduce-noinit', '[1, 2, 3].reduce((a, b) => a * b)');
consts('more/obj-hasownproperty', "String(({a: 1}).hasOwnProperty('a'))");

// Each Babel visitor passes its own helpers to evaluate(). Outside create() some are missing.
const raw = (id, code, extra) => cases.push({ id, mode: 'raw', code: `${IMPORT}\n${code}\n`, ...extra });
raw('ctx/vars-first-that-works', "export const v = stylex.defineVars({ c: stylex.firstThatWorks('red', 'blue') });");
raw('ctx/consts-first-that-works', "export const c = stylex.defineConsts({ a: stylex.firstThatWorks('red', 'blue') });");
raw('ctx/consts-import', "import { tokens } from './vars.stylex';\nexport const c = stylex.defineConsts({ a: tokens.color });", { filename: '{{DIR}}/fixtures/c.stylex.js', options: { unstable_moduleResolution: { type: 'commonJS', rootDir: '{{DIR}}' } } });
raw('ctx/create-default-marker', "export const s = stylex.create({ a: { color: stylex.defaultMarker() } });");

// Babel's path.resolve() follows constant bindings without the evaluator's checks.
create('resolve/stops-at-violation', 'a', { pre: "const a = b;\nlet b = 'red';\nb = 'blue';" });
// It follows an alias past a parameter of the same name. The value it ends at may still read one.
create('resolve/alias-past-parameter', 'f(2)', { prop: 'opacity', pre: 'const a = 10;\nconst b = a;\nconst f = (a) => b + a;' });
create('resolve/alias-past-callback-parameter', '[1, 2].map((a) => a + b).join()', { pre: 'const a = 10;\nconst b = a;' });
create('resolve/expression-sees-parameter', 'f(2)', { prop: 'opacity', pre: 'const a = 10;\nconst b = a + 1;\nconst f = (a) => b;' });
raw('resolve/alias-of-enclosing-parameter', 'export function g(a) {\n  const b = a;\n  const f = (a) => b + a;\n  const styles = stylex.create({ a: { opacity: f(2) } });\n  return styles;\n}');
create('resolve/cycle', 'o1.p', { pre: 'const v1 = v2;\nconst v2 = v1;\nconst o1 = { p: 1, a: v2 };' });
create('seen/failed-node-again', "o1[k]", {
  pre: "const k = 'a';\nvar v1 = ({a: 1, [(0.5 ? v2 : 0x10)]: 1});\nlet v2 = v1;\nconst o1 = { p: (7 || ({...v1, z: 2})), a: v2 };",
});

module.exports = { cases, compose, FILENAME };
