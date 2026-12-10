'use strict';
/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// Second, independent StyleX program generator. It shares no code with tools/fuzz and aims at
// what that one rarely makes: evaluator edge cases (expression trees over local constants,
// built-in methods, spreads, computed keys, number formatting), import forms and module
// resolution (aliases, importSources, theme files on disk, cross-file parsing), themes and the
// nested APIs, and odd option combinations.
//   gen(seed, i) -> { code, filename, options, syntax, files, tags }
// `$ROOT` in filenames and options is the scratch app root the differ writes `files` under.

const crypto = require('node:crypto');

// xoshiro128** seeded from sha256(seed:i)
function rng(seed, i) {
  const h = crypto.createHash('sha256').update(`${seed}:${i}`).digest();
  let a = h.readUInt32LE(0) | 1;
  let b = h.readUInt32LE(4);
  let c = h.readUInt32LE(8);
  let d = h.readUInt32LE(12);
  const next = () => {
    const r = Math.imul(((Math.imul(b, 5) << 7) | (Math.imul(b, 5) >>> 25)) >>> 0, 9) >>> 0;
    const t = b << 9;
    c ^= a;
    d ^= b;
    b ^= c;
    a ^= d;
    c ^= t;
    d = (d << 11) | (d >>> 21);
    return r / 4294967296;
  };
  const R = {
    f: next,
    int: (n) => Math.floor(next() * n),
    pick: (arr) => arr[Math.floor(next() * arr.length)],
    chance: (p) => next() < p,
    weighted: (pairs) => {
      const total = pairs.reduce((s, p) => s + p[0], 0);
      let x = next() * total;
      for (const [w, v] of pairs) {
        if ((x -= w) < 0) return v;
      }
      return pairs[pairs.length - 1][1];
    },
  };
  return R;
}

const js = (v) => JSON.stringify(v);
const IDENT = /^[A-Za-z_$][\w$]*$/;
const keyText = (k) => (IDENT.test(k) ? k : js(k));

// ------------------------------------------------------------------------------------ options

function genOptions(R, tags) {
  const o = {};
  const flag = (name, p = 0.25) => {
    if (R.chance(p)) {
      o[name] = R.chance(0.6);
      tags.push(`opt:${name}=${o[name]}`);
    }
  };
  o.unstable_moduleResolution = R.weighted([
    [5, { type: 'commonJS', rootDir: '$ROOT' }],
    [2, { type: 'haste' }],
    [3, { type: 'experimental_crossFileParsing', rootDir: '$ROOT' }],
    [1, { type: 'commonJS' }],
  ]);
  tags.push(`resolution:${o.unstable_moduleResolution.type}`);
  if (R.chance(0.35)) {
    o.classNamePrefix = R.pick(['x', 'a', 'sx', 'X_', 'abc-', '_', 'ü', 'h', 'pre$', 'x9', '0', 'x-', '', 'very-long-prefix-']);
    tags.push('opt:classNamePrefix');
  }
  flag('dev', 0.3);
  flag('test', 0.15);
  flag('debug', 0.15);
  if (R.chance(0.3)) {
    o.runtimeInjection = R.pick([true, false, '@stylexjs/stylex/lib/stylex-inject', './inject.js', { from: 'my-runtime', as: 'inject' }, { from: './rt.js', as: 'insert' }]);
    tags.push(`opt:runtimeInjection=${typeof o.runtimeInjection}`);
  }
  if (R.chance(0.4)) {
    o.styleResolution = R.pick(['application-order', 'property-specificity', 'legacy-expand-shorthands']);
    tags.push(`opt:styleResolution=${o.styleResolution}`);
  }
  for (const n of [
    'enableInlinedConditionalMerge',
    'enableMinifiedKeys',
    'enableDebugClassNames',
    'enableDebugDataProp',
    'enableDevClassNames',
    'enableLegacyValueFlipping',
    'enableLogicalStylesPolyfill',
    'enableMediaQueryOrder',
    'enableFontSizePxToRem',
    'treeshakeCompensation',
    'enableLTRRTLComments',
  ]) {
    flag(n, 0.15);
  }
  if (R.chance(0.08)) {
    o.definedStylexCSSVariables = R.pick([{ primary: 'red' }, { 'brand-color': '#00f', gap: 8 }, {}]);
    tags.push('opt:definedStylexCSSVariables');
  }
  if (R.chance(0.04)) {
    // an option with a value of the wrong type
    const [k, v] = R.pick([['dev', 'yes'], ['classNamePrefix', 5], ['styleResolution', 'bogus'], ['importSources', 'stylex'], ['runtimeInjection', 3], ['test', 1], ['enableMinifiedKeys', 'no'], ['propertyValidationMode', 'loud'], ['unstable_moduleResolution', { type: 'nope' }], ['env', 'x'], ['debugFilePath', 'x']]);
    o[k] = v;
    tags.push(`opt:invalid:${k}`);
  }
  if (R.chance(0.15)) {
    o.propertyValidationMode = R.pick(['throw', 'warn', 'silent']);
    tags.push(`opt:propertyValidationMode=${o.propertyValidationMode}`);
  }
  if (R.chance(0.2)) {
    o.env = R.pick([
      { brand: 'tomato', size: 4 },
      { theme: { primary: '#00f', gap: 8 }, list: [1, 2, 3] },
      { 'odd-key': 'x', n: -0.5 },
      { scale: { __fn: '(n) => n * 4 + "px"' }, brand: 'tomato', theme: { primary: '#00f' } },
      { pick: { __fn: '(a, b) => (a > b ? a : b)' }, size: 4 },
    ]);
    tags.push('opt:env');
  }
  if (R.chance(0.12)) {
    o.debugFilePath = { __fn: R.pick(["(f) => 'dbg/' + f.split('/').pop()", "(f) => f.replace(/\\.[jt]sx?$/, '')", '() => ""']) };
    tags.push('opt:debugFilePath');
  }
  return o;
}

// ------------------------------------------------------------------------------------ imports

// How the main file reaches StyleX. Returns the import text and a namer for API calls.
function genImport(R, o, tags) {
  const source = R.weighted([
    [8, 'default'],
    [1, 'stylex'],
    [1, 'custom'],
    [1, 'rsd'],
  ]);
  let from = '@stylexjs/stylex';
  if (source === 'stylex') {
    o.importSources = ['stylex'];
    from = 'stylex';
  } else if (source === 'custom') {
    o.importSources = R.chance(0.5) ? ['@acme/styles', '@stylexjs/stylex'] : ['@acme/styles'];
    from = '@acme/styles';
  } else if (source === 'rsd') {
    o.importSources = [{ from: 'react-strict-dom', as: 'css' }];
    tags.push('import:rsd');
    // react-strict-dom style: a named export that is the StyleX namespace
    const local = R.pick(['css', 'sx']);
    const text = local === 'css' ? `import { css } from 'react-strict-dom';` : `import { css as sx } from 'react-strict-dom';`;
    return { text, api: (name) => `${local}.${name}`, from: 'react-strict-dom', ns: local };
  }
  tags.push(`import:${source}`);
  const form = R.weighted([
    [5, 'namespace'],
    [2, 'default'],
    [3, 'named'],
    [1, 'require'],
    [1, 'requireDestructure'],
  ]);
  tags.push(`importForm:${form}`);
  const ns = R.pick(['stylex', 'sx', 'S', '_stylex', '$']);
  if (form === 'namespace') return { text: `import * as ${ns} from ${js(from)};`, api: (n) => `${ns}.${n}`, from, ns };
  if (form === 'default') return { text: `import ${ns} from ${js(from)};`, api: (n) => `${ns}.${n}`, from, ns };
  if (form === 'require') return { text: `const ${ns} = require(${js(from)});`, api: (n) => `${ns}.${n}`, from, ns };
  // named: each API gets a local name, sometimes aliased
  const names = new Map();
  const api = (n) => {
    const root = n.split('.')[0];
    if (!names.has(root)) names.set(root, R.chance(0.3) ? `${root}_${names.size}` : root);
    return [names.get(root), ...n.split('.').slice(1)].join('.');
  };
  return {
    get text() {
      const specs = [...names].map(([k, v]) => (k === v ? k : `${k}: ${v}`));
      if (form === 'requireDestructure') return specs.length ? `const { ${specs.join(', ')} } = require(${js(from)});` : `require(${js(from)});`;
      return specs.length ? `import { ${[...names].map(([k, v]) => (k === v ? k : `${k} as ${v}`)).join(', ')} } from ${js(from)};` : `import ${js(from)};`;
    },
    api,
    from,
    named: true,
  };
}

// ------------------------------------------------------------------------------------ evaluator

const STR_LITS = ['red', 'blue', '#0af', 'rgb(1 2 3)', '10px', '1em', 'auto', 'none', '', ' x ', 'ü', 'é', '0', '-1', '1e3', 'var(--x)', 'calc(1px + 2px)', 'Red', 'solid', 'center', 'inherit', '1px solid red', 'x-y', '50%'];
const RARE_STR_LITS = ['a"b', "it's", '😀', 'a\\b', 'line\nbreak', 'url(a.png)', '\u00a0', 'A\tB'];
const NUM_LITS = ['0', '1', '2', '4', '8', '16', '0.5', '1.5', '-1', '-0', '0.1', '0.2', '100', '255', '1e21', '1e-7', '0x10', '0o7', '0b11', '1_000', '.5', '5.', '33.333333333', '2e-3', '123456789012', 'NaN', 'Infinity'];

class Scope {
  constructor(R) {
    this.R = R;
    this.decls = [];
    this.nums = [];
    this.strs = [];
    this.objs = []; // { name, keys: {k: 'num'|'str'} }
    this.arrs = []; // { name, kind }
    this.fns = []; // { name, arity, ret }
    this.n = 0;
  }
  fresh(p) {
    return `${p}${this.n++}`;
  }
}

function num(R, S, d) {
  if (d <= 0 || R.chance(0.25)) {
    if (S.nums.length && R.chance(0.4)) return R.pick(S.nums);
    return R.pick(NUM_LITS);
  }
  const k = R.int(34);
  const a = () => num(R, S, d - 1);
  const s = () => str(R, S, d - 1);
  switch (k) {
    case 0:
    case 1:
    case 2:
      return `(${a()} ${R.pick(['+', '-', '*', '/', '%', '**'])} ${a()})`;
    case 3:
      return `-(${a()})`;
    case 4:
      return `+(${s()})`;
    case 5:
      return `Math.${R.pick(['max', 'min'])}(${a()}, ${a()}${R.chance(0.3) ? `, ${a()}` : ''})`;
    case 6:
      return `Math.${R.pick(['round', 'floor', 'ceil', 'abs', 'sqrt', 'trunc', 'sign', 'cbrt', 'log2'])}(${a()})`;
    case 7:
      return `Math.pow(${a()}, ${R.pick(['2', '0.5', '3', '-1'])})`;
    case 8:
      return `${R.chance(0.1) ? R.pick(['parseInt', 'parseFloat']) : 'Number'}(${R.pick([js('12px'), js('1.5em'), js(' 7 '), js('0x1f'), js('abc'), s()])})`;
    case 9:
      return `(${s()}).length`;
    case 10:
      if (S.arrs.length) return `${R.pick(S.arrs).name}.length`;
      return a();
    case 11:
      if (S.arrs.length) {
        const arr = R.pick(S.arrs.filter((x) => x.kind === 'num').concat([{ name: '[1, 2, 3]' }]));
        return `${arr.name}[${R.pick(['0', '1', '2', '-1', '5'])}]`;
      }
      return a();
    case 12:
      if (S.objs.length) {
        const o = R.pick(S.objs);
        const nk = Object.keys(o.keys).filter((k) => o.keys[k] === 'num');
        if (nk.length) return R.chance(0.7) ? `${o.name}${IDENT.test(nk[0]) && R.chance(0.6) ? `.${R.pick(nk.filter((k) => IDENT.test(k)).concat(nk[0]))}` : `[${js(R.pick(nk))}]`}` : `${o.name}?.${'missing'} ?? ${a()}`;
      }
      return a();
    case 13:
      return `(${cond(R, S, d - 1)} ? ${a()} : ${a()})`;
    case 14:
      return `(${a()} ${R.pick(['|', '&', '^', '<<', '>>', '>>>'])} ${a()})`;
    case 15:
      return `~(${a()})`;
    case 16:
      if (S.fns.length) {
        const f = R.pick(S.fns.filter((x) => x.ret === 'num').concat(S.fns.slice(0, 0)));
        if (f) return `${f.name}(${Array.from({ length: f.arity }, () => a()).join(', ')})`;
      }
      return a();
    case 17:
      return R.chance(0.1) ? `Number.${R.pick(['MAX_SAFE_INTEGER', 'EPSILON', 'MIN_VALUE'])}` : `Math.${R.pick(['PI', 'E', 'SQRT2'])}`;
    case 18:
      return `(${a()} ${R.pick(['||', '??', '&&'])} ${a()})`;
    case 19:
      return `[${a()}, ${a()}].reduce((x, y) => x + y, 0)`;
    case 20:
      return `Math.round(${a()} * 100) / 100`;
    case 22:
      return `[${a()}, ${a()}, ${a()}].map((v, i) => v * i)[${R.int(3)}]`;
    case 23:
      return `[${a()}, ${a()}].map((v, i, arr) => arr.length + v)[0]`;
    case 24:
      if (S.objs.length) return `(${js(R.pick(['a', 'gap', 'x2', 'zz']))} in ${R.pick(S.objs).name} ? ${a()} : ${a()})`;
      return a();
    case 25:
      if (S.objs.length) return `(${R.pick(S.objs).name}?.${R.pick(['a', 'gap', 'missing'])} ?? ${a()})`;
      return `(void 0 ?? ${a()})`;
    case 26:
      return `Object.values({ a: ${a()}, b: ${a()} }).reduce((x, y) => x + y, 0)`;
    case 27:
      return `Object.entries({ k: ${a()} }).length`;
    case 28:
      return `(${a()} ${R.pick(['<', '<=', '>=', '==', '!=', '==='])} ${a()} ? 1 : 0)`;
    case 29:
      if (S.fns.length) return `[1, 2].map(${R.pick(S.fns).name})[1]`;
      return a();
    case 32:
    case 33:
      // coercion and holes
      return R.pick([
        `'5' * ${R.pick(["'2'", '2', '[3]', 'true', 'null'])}`,
        `'5' - ${R.pick(['2', "'1'", 'false', '[]'])}`,
        `+${R.pick(['[]', '[5]', "''", "' 12 '", 'true', 'null', "'0x10'", "'1e3'", "'-'"])}`,
        `${R.pick(['null', 'true', 'false', '[]', '[2]'])} + ${a()}`,
        `[1, , 3].length`,
        `[, 1].indexOf(undefined)`,
        `[NaN].indexOf(NaN)`,
        `[NaN].includes(NaN) ? 1 : 0`,
        `Array.from('abc').length`,
        `Array.from({ length: ${R.int(4)} }).length`,
        `[${a()}, ${a()}].reduce((acc, x, i) => acc + x * i, 0)`,
        `[${a()}, ${a()}].reduceRight((acc, x) => acc - x)`,
        `Object.is(${R.pick(['-0', '0', 'NaN'])}, ${R.pick(['-0', '0', 'NaN'])}) ? 1 : 0`,
        `Number.isNaN(${a()}) ? 1 : 0`,
        `isNaN(${R.pick(["'x'", "'12'", 'undefined', '[]'])}) ? 1 : 0`,
        `isFinite(${R.pick(["'12'", 'Infinity', "'1e400'"])}) ? 1 : 0`,
        `1 / ${R.pick(['0', '-0', 'Infinity'])}`,
        `${a()} % ${R.pick(['0', '-0', 'Infinity', '-3'])}`,
        `(${a()}) ** ${R.pick(['0', '-0', 'NaN', '0.5', '-2'])}`,
        `~~${a()}`,
        `${a()} | 0`,
        `${a()} >>> 0`,
      ]);
    case 30:
    case 31:
      // a wider set of built-ins, each returning a number
      return R.pick([
        `Math.hypot(${a()}, ${a()})`,
        `Math.atan2(${a()}, ${a()})`,
        `Math.${R.pick(['log10', 'log1p', 'expm1', 'fround', 'clz32', 'exp', 'sinh', 'tanh', 'asin', 'acos'])}(${a()})`,
        `Math.imul(${a()}, ${a()})`,
        `Number.isInteger(${a()}) ? 1 : 0`,
        `Number.parseFloat(${s()})`,
        `parseInt(${js(R.pick(['11', 'ff', '0x1f', '  42px', '-7']))}, ${R.pick(['2', '16', '10', '36'])})`,
        `[${a()}, ${a()}, ${a()}].${R.pick(['find', 'findLast'])}((x) => x > 1) ?? 0`,
        `[${a()}, ${a()}].${R.pick(['findIndex', 'findLastIndex'])}((x) => x > 1)`,
        `[${a()}, ${a()}].${R.pick(['some', 'every'])}((x) => x > 1) ? 1 : 0`,
        `[[${a()}], [${a()}, ${a()}]].flat().length`,
        `[${a()}, ${a()}].flatMap((x) => [x, x]).length`,
        `[${a()}, ${a()}, ${a()}].toSorted((x, y) => y - x)[0]`,
        `Array.of(${a()}, ${a()}).length`,
        `${s()}.${R.pick(['indexOf', 'lastIndexOf'])}(${js(R.pick(['e', 'x', '']))})`,
        `${s()}.codePointAt(0) ?? 0`,
        // ICU-dependent (A24): rare
        R.chance(0.1) ? `${s()}.localeCompare(${s()})` : `${s()}.length`,
        `String.fromCharCode(${R.pick(['65', '97', '0x263a'])}).length`,
      ]);
    default:
      return `(${a()}, ${a()})`;
  }
}

function str(R, S, d) {
  if (d <= 0 || R.chance(0.25)) {
    if (S.strs.length && R.chance(0.4)) return R.pick(S.strs);
    return js(R.chance(0.08) ? R.pick(RARE_STR_LITS) : R.pick(STR_LITS));
  }
  const a = () => str(R, S, d - 1);
  const n = () => num(R, S, d - 1);
  switch (R.int(32)) {
    case 0:
    case 1:
      return `${n()} + ${js(R.pick(['px', 'em', '%', 'ms', 'deg', '']))}`;
    case 2:
      return `\`${R.pick(['', 'calc(', 'x-'])}\${${n()}}${R.pick(['px', 'rem', ' ', ''])}\${${a()}}\``;
    case 3:
      return `(${a()} + ${a()})`;
    case 4:
      return `String(${n()})`;
    case 5:
      return R.chance(0.03) ? `(${n()}).toFixed(${R.int(4)})` : `${n()} + 'px'`;
    case 6:
      return `(${a()}).${R.pick(['toUpperCase', 'toLowerCase', 'trim', 'trimStart', 'trimEnd'])}()`;
    case 7:
      return `(${a()}).${R.pick(['padStart', 'padEnd'])}(${R.int(8)}, ${js(R.pick(['0', ' ', 'ab']))})`;
    case 8:
      return `(${a()}).repeat(${R.int(3)})`;
    case 9:
      return `(${a()}).${R.pick(['slice', 'substring'])}(${R.pick(['0', '1', '-2', '2, 4'])})`;
    case 10:
      return `(${a()}).${R.pick(['replace', 'replaceAll'])}(${js(R.pick(['e', 'x', 'p']))}, ${js(R.pick(['E', '', '-']))})`;
    case 11:
      return `(${a()}).split(${js(R.pick(['', ' ', 'e']))}).join(${js(R.pick(['-', '', ', ']))})`;
    case 12:
      if (S.arrs.length) return `${R.pick(S.arrs).name}.join(${js(R.pick([' ', ', ', '']))})`;
      return a();
    case 13:
      return `(typeof ${R.pick([`(${n()})`, `(${a()})`, 'null', '{}', '[]'])})`;
    case 14:
      if (S.objs.length) {
        const o = R.pick(S.objs);
        const sk = Object.keys(o.keys).filter((k) => o.keys[k] === 'str');
        if (sk.length) return `${o.name}[${js(R.pick(sk))}]`;
      }
      return a();
    case 15:
      return `(${cond(R, S, d - 1)} ? ${a()} : ${a()})`;
    case 16:
      if (S.fns.length) {
        const f = R.pick(S.fns.filter((x) => x.ret === 'str'));
        if (f) return `${f.name}(${Array.from({ length: f.arity }, () => (R.chance(0.5) ? n() : a())).join(', ')})`;
      }
      return a();
    case 17:
      return `[${a()}, ${n()}].join(${js(R.pick([' ', ',']))})`;
    case 18:
      return `(${a()}).concat(${a()})`;
    case 19:
      return `(${a()}).charAt(${R.int(3)})`;
    case 20:
      return `(${a()} || ${a()})`;
    case 22:
      return `${a()}.replace(${js(R.pick(['e', 'x', 'p']))}, (m) => m.toUpperCase())`;
    case 23:
      return `[${a()}, ${a()}].map((v, i) => v + i).join(${js(R.pick(['', '-']))})`;
    case 24:
      return `\`\${\`\${${a()}}-\${${n()}}\`}x\``;
    case 25:
      return `${a()}.split('').reverse().join('')`;
    case 26:
      return `${a()}.startsWith(${js(R.pick(['r', 'b', '1']))}) ? ${a()} : ${a()}`;
    case 27:
      return `Object.keys({ [${a()}]: 1 })[0]`;
    case 30:
    case 31:
      // string coercion
      return R.pick([
        `${R.pick(['[1, 2]', '[]', '[null]', '[undefined, 1]', '[[1, [2, 3]]]', '{}', 'null', 'undefined', 'true', '-0', '1e21', '1e-7', '0.1 + 0.2', '2 ** 53', '-1e-7', '123456789012345680000'])} + ''`,
        `String(${R.pick(['[1, [2, 3]]', '-0', 'null', '[,]', '0.000001', '1e-7', '100 / 3', '-1 / 3'])})`,
        `[1, , 3].join(${js(R.pick(['-', '']))})`,
        `[${a()}, null, undefined].join()`,
        `\`\${${R.pick(['[1, 2]', 'null', '-0', '{}', '1e21'])}}\``,
        `${a()}.concat(${R.pick(['1', '[2, 3]', 'null', 'true'])})`,
        `(${n()}).toString()`,
        `typeof ${R.pick(['NaN', 'null', '[]', '(() => 1)', 'undefined', "''", '1n'])}`,
      ]);
    case 28:
    case 29:
      return R.pick([
        `${a()}.at(${R.pick(['0', '-1', '5'])}) ?? ''`,
        `(${n()}).toString(${R.pick(['2', '16', '36'])})`,
        `(${n()}).toPrecision(${1 + R.int(4)})`,
        `${a()}.${R.pick(['endsWith', 'includes', 'startsWith'])}(${js(R.pick(['x', 'px', '']))}) ? 'y' : 'n'`,
        R.chance(0.1) ? `${a()}.normalize(${js(R.pick(['NFC', 'NFD']))})` : `${a()}.trimLeft()`,
        `String.fromCharCode(${R.pick(['65, 66', '0x263a', '97'])})`,
        `[${a()}, ${a()}].toSorted().join(',')`,
        `[${a()}, ${a()}].toReversed().join(' ')`,
        `${a()}.${R.pick(['trimLeft', 'trimRight'])}()`,
        `JSON.stringify(${a()})`,
        `${a()}.substr(${R.int(3)}, ${R.int(3)})`,
        `encodeURIComponent(${a()})`,
      ]);
    default:
      return R.chance(0.1) ? `String.raw\`a\${${a()}}b\`` : `\`\${${a()}}\``;
  }
}

function cond(R, S, d) {
  const n = () => num(R, S, d);
  const s = () => str(R, S, d);
  return R.pick([`${n()} > ${n()}`, `${s()} === ${s()}`, `${n()} !== ${n()}`, `!(${n()})`, `(${s()}).includes(${js(R.pick(['e', 'px', '']))})`, R.pick(['true', 'false', 'null', 'undefined', '0', '""'])]);
}

function genLocals(R, S, tags) {
  const count = R.int(5);
  for (let i = 0; i < count; i++) {
    const kind = R.weighted([
      [3, 'num'],
      [3, 'str'],
      [2, 'obj'],
      [2, 'arr'],
      [2, 'fn'],
    ]);
    const decl = R.weighted([
      [20, 'const'],
      [1, 'let'],
      [1, 'var'],
    ]);
    if (kind === 'num') {
      const name = S.fresh('n');
      S.decls.push(`${decl} ${name} = ${num(R, S, 2)};`);
      S.nums.push(name);
    } else if (kind === 'str') {
      const name = S.fresh('s');
      S.decls.push(`${decl} ${name} = ${str(R, S, 2)};`);
      S.strs.push(name);
    } else if (kind === 'obj') {
      const name = S.fresh('o');
      const keys = {};
      const parts = [];
      const nk = 1 + R.int(4);
      const seen = new Set();
      for (let k = 0; k < nk; k++) {
        const key = R.chance(0.06) ? R.pick(['constructor', 'toString', '__proto__', 'hasOwnProperty', '']) : R.pick(['a', 'b', 'gap', 'color', 'my-key', '0', '1.5', 'default', 'ü', 'x2']);
        if (seen.has(key)) continue;
        seen.add(key);
        const t = R.chance(0.5) ? 'num' : 'str';
        if (key === '__proto__' && R.chance(0.5)) tags.push('eval:__proto__');
        // Babel reads these off the prototype (DIFFERENCES.md, "Babel bugs").
        if (key === 'toString' || key === 'hasOwnProperty') tags.push('eval:protoKey');
        const kt = R.chance(0.15) ? `[${js(key)}]` : keyText(key);
        parts.push(`${kt}: ${t === 'num' ? num(R, S, 1) : str(R, S, 1)}`);
        if (key !== '__proto__' || kt.startsWith('[')) keys[key] = t;
      }
      if (S.objs.length && R.chance(0.3)) {
        const base = R.pick(S.objs);
        parts.splice(R.int(parts.length + 1), 0, `...${base.name}`);
        Object.assign(keys, base.keys);
        tags.push('eval:objectSpread');
      }
      S.decls.push(`${decl} ${name} = { ${parts.join(', ')} };`);
      S.objs.push({ name, keys });
    } else if (kind === 'arr') {
      const name = S.fresh('a');
      const k = R.chance(0.6) ? 'num' : 'str';
      const el = () => (k === 'num' ? num(R, S, 1) : str(R, S, 1));
      let init = `[${Array.from({ length: 1 + R.int(4) }, el).join(', ')}]`;
      const tr = R.int(8);
      if (tr === 1 && k === 'num') init = `${init}.map((x) => x * 2)`;
      if (tr === 2 && k === 'num') init = `${init}.filter((x) => x > 1)`;
      if (tr === 3) init = R.chance(0.2) ? `[...${init}, ${el()}]` : `${init}.reverse()`;
      if (tr === 4) init = `${init}.slice(${R.int(2)})`;
      if (tr === 5) init = `${init}.concat([${el()}])`;
      if (tr === 6 && k === 'num') init = `Array.from({ length: ${1 + R.int(3)} }, (_, i) => i * ${num(R, S, 0)})`;
      if (tr === 7 && S.objs.length) {
        init = `Object.${R.pick(['keys', 'values'])}(${R.pick(S.objs).name})`;
        S.decls.push(`${decl} ${name} = ${init};`);
        S.arrs.push({ name, kind: 'str' });
        continue;
      }
      if (tr) tags.push('eval:arrayMethod');
      S.decls.push(`${decl} ${name} = ${init};`);
      S.arrs.push({ name, kind: k });
    } else {
      const name = S.fresh('f');
      const arity = 1 + R.int(2);
      const ret = R.chance(0.5) ? 'num' : 'str';
      const params = Array.from({ length: arity }, (_, i) => `p${i}${R.chance(0.2) ? ` = ${R.pick(NUM_LITS.slice(0, 6))}` : ''}`);
      const body = ret === 'num' ? `p0 * ${num(R, S, 1)}${arity > 1 ? ' + p1' : ''}` : `${str(R, S, 1)} + p0`;
      S.decls.push(
        R.chance(0.6)
          ? `${decl} ${name} = (${params.join(', ')}) => ${R.chance(0.3) ? `{ return ${body}; }` : body};`
          : `function ${name}(${params.join(', ')}) { return ${body}; }`,
      );
      S.fns.push({ name, arity, ret });
      tags.push('eval:localFunction');
    }
  }
}

// ------------------------------------------------------------------------------------ themes

function genThemeFile(R, imp, o, tags, mainDir) {
  // themes in a .stylex file, imported by the main file
  const resolution = o.unstable_moduleResolution.type;
  const mode = R.weighted([
    [6, 'relative'],
    [2, 'alias'],
    [1, 'package'],
    [resolution === 'haste' ? 2 : 0, 'haste'],
    [resolution === 'haste' ? 0 : 1, 'ext'],
    [resolution === 'haste' ? 0 : 1, 'barrel'],
  ]);
  let path = R.pick(['tokens.stylex.js', 'theme/vars.stylex.js', 'src/tokens.stylex.ts', 'deep/a/b/c.stylex.mjs']);
  const extraFiles = [];
  if (mode === 'package') {
    path = R.pick(['node_modules/@ds/tokens/src/colors.stylex.js', 'node_modules/ds-tokens/colors.stylex.js']);
    const pkgDir = path.replace(/\/(src\/)?colors\.stylex\.js$/, '');
    const pkgName = pkgDir.replace('node_modules/', '');
    const withExports = R.chance(0.5);
    const sub = path.slice(pkgDir.length + 1);
    extraFiles.push({
      path: `${pkgDir}/package.json`,
      code: js(withExports ? { name: pkgName, version: '1.0.0', exports: { './colors.stylex': `./${sub}`, './package.json': './package.json' } } : { name: pkgName, version: '1.0.0', main: 'index.js' }),
      noCompile: true,
    });
    tags.push(`theme:package${withExports ? ':exports' : ''}`);
    var packageSpec = withExports ? `${pkgName}/colors.stylex` : `${pkgName}/${sub.replace(/\.js$/, R.chance(0.5) ? '' : '.js')}`;
  }
  if (mode === 'ext') {
    path = path.replace('.stylex.', '.theme.');
    o.unstable_moduleResolution = { ...o.unstable_moduleResolution, themeFileExtension: '.theme' };
    tags.push('theme:themeFileExtension');
  }
  const nested = R.chance(0.3);
  const vars = {};
  const lines = [`import * as stylex from '@stylexjs/stylex';`];
  const exports = [];
  const nv = 1 + R.int(4);
  const varParts = [];
  for (let i = 0; i < nv; i++) {
    const name = R.pick(['primary', 'bg', 'gap', 'radius', 'font', 'shadow', 'z', 'my-var', 'text2']) + (i ? i : '');
    const kind = R.pick(['color', 'length', 'plain', 'cond', 'typed']);
    let v;
    if (kind === 'color') v = js(R.pick(['red', '#123', 'rgb(0 0 0 / .5)', 'transparent']));
    else if (kind === 'length') v = js(R.pick(['4px', '1rem', '0', 'calc(2px * 3)']));
    else if (kind === 'plain') v = R.pick(['4', '0', '1.5', js('none')]);
    else if (kind === 'cond') v = `{ default: ${js(R.pick(['red', '4px', 'x']))}, ${js(R.pick(['@media (prefers-color-scheme: dark)', '@media (min-width: 800px)', '@supports (color: oklch(0 0 0))']))}: ${js(R.pick(['blue', '8px', 'y']))} }`;
    else {
      const [ty, tv] = R.pick([['color', js('red')], ['length', js('4px')], ['number', '1'], ['integer', '2'], ['angle', js('0deg')], ['time', js('1s')], ['percentage', js('50%')], ['color', `{ default: 'red', '@media (prefers-color-scheme: dark)': 'blue' }`]]);
      v = `stylex.types.${ty}(${tv})`;
    }
    if (kind === 'typed') tags.push('theme:typed');
    // zero-argument function values, which defineVars evaluates
    if (R.chance(0.12)) {
      const prev = Object.keys(vars);
      v = prev.length && R.chance(0.5) ? `() => ${R.pick(['vars', 'tokens', 'colors'])}.${prev[0].replace(/[^\w]/g, '')}` : `() => ${v}`;
      tags.push('theme:fnValue');
    }
    vars[name] = kind;
    varParts.push(`${keyText(name)}: ${v}`);
  }
  let varsName = R.pick(['vars', 'tokens', 'colors']);
  if (nested) {
    tags.push('theme:nested');
    lines.push(`export const ${varsName} = stylex.unstable_defineVarsNested({ button: { ${varParts.join(', ')} }, ${R.chance(0.5) ? `card: { pad: '4px' }` : ''} });`);
  } else {
    lines.push(`export const ${varsName} = stylex.defineVars({ ${varParts.join(', ')} });`);
  }
  exports.push(varsName);
  let constsName = null;
  if (R.chance(0.5)) {
    constsName = 'consts';
    if (nested && R.chance(0.5)) {
      lines.push(`export const consts = stylex.unstable_defineConstsNested({ bp: { sm: '@media (max-width: 600px)', lg: '@media (min-width: 1200px)' }, size: { s: 4 } });`);
      tags.push('theme:constsNested');
    } else {
      lines.push(`export const consts = stylex.defineConsts({ sm: '@media (max-width: 600px)', accent: 'hotpink', n: 3, ['my-k']: '1px' });`);
      tags.push('theme:consts');
    }
    exports.push('consts');
  }
  if (R.chance(0.2)) {
    lines.push(`export const marker = stylex.defineMarker();`);
    tags.push('theme:marker');
  }
  if (R.chance(0.15)) {
    lines.push(`export const fade = stylex.keyframes({ from: { opacity: 0 }, to: { opacity: 1 } });`);
    tags.push('theme:keyframesInStylexFile');
  }
  let rel = require('node:path').posix.relative(mainDir, path);
  if (!rel.startsWith('.')) rel = `./${rel}`;
  const spec =
    mode === 'alias'
      ? 'alias'
      : R.weighted([
          [5, rel.replace(/\.(m?js|ts)$/, R.chance(0.5) ? '' : '.$1')],
          [1, rel],
        ]);
  let importSpec = spec;
  if (mode === 'package') importSpec = packageSpec;
  if (mode === 'haste') {
    importSpec = path.split('/').pop().replace(/\.(m?js|ts)$/, R.chance(0.7) ? '' : '.$1');
    tags.push('theme:hasteName');
  }
  if (spec === 'alias') {
    o.aliases = { '@app/*': ['$ROOT/*'] };
    importSpec = `@app/${path.replace(/\.(m?js|ts)$/, '')}`;
    if (R.chance(0.4)) o.rewriteAliases = true;
    tags.push(`theme:alias${o.rewriteAliases ? ':rewrite' : ''}`);
  }
  importSpec = importSpec.replace(/\.\$1$/, '');
  // cross-file parsing reads the file itself, so it needs the real file name
  if (o.unstable_moduleResolution.type === 'experimental_crossFileParsing' && mode !== 'package' && !/\.(m?js|ts)$/.test(importSpec)) importSpec += path.match(/\.(m?js|ts)$/)[0];
  if (/\.ts$/.test(path) && !/\.ts$/.test(importSpec) && R.chance(0.5)) importSpec += '.ts';
  if (mode === 'barrel') {
    // a non-StyleX index file re-exporting the theme file
    const P = require('node:path').posix;
    const dir = P.dirname(path);
    const base = './' + P.basename(path).replace(/\.(m?js|ts)$/, R.chance(0.5) ? '' : '.$1').replace(/\.\$1$/, '');
    const names = [varsName, constsName].filter(Boolean);
    extraFiles.push({
      path: `${dir === '.' ? '' : dir + '/'}index.js`,
      code: R.pick([`export * from '${base}';\n`, `export { ${names.join(', ')} } from '${base}';\n`, `import { ${names[0]} } from '${base}';\nexport { ${names[0]} };\n`]),
      noCompile: true,
    });
    let d = P.relative(mainDir, dir === '.' ? '' : dir) || '.';
    if (!d.startsWith('.')) d = `./${d}`;
    importSpec = R.chance(0.5) ? d : `${d}/index${R.chance(0.5) ? '.js' : ''}`;
    tags.push('theme:barrel');
  }
  return { path, code: lines.join('\n') + '\n', importSpec, varsName, vars, nested, constsName, hasMarker: lines.some((l) => l.includes('marker')), exports, extraFiles };
}

// ------------------------------------------------------------------------------------ styles

const PROPS = [
  ['color', 'str'],
  ['backgroundColor', 'str'],
  ['width', 'num'],
  ['height', 'num'],
  ['padding', 'num'],
  ['margin', 'num'],
  ['marginInlineStart', 'num'],
  ['opacity', 'num'],
  ['zIndex', 'num'],
  ['fontSize', 'num'],
  ['lineHeight', 'num'],
  ['flexGrow', 'num'],
  ['borderRadius', 'num'],
  ['gap', 'num'],
  ['transitionDuration', 'str'],
  ['content', 'str'],
  ['fontFamily', 'str'],
  ['gridTemplateAreas', 'str'],
  ['boxShadow', 'str'],
  ['textShadow', 'str'],
  ['transform', 'str'],
  ['--custom-prop', 'str'],
  ['animationName', 'str'],
  ['float', 'str'],
  ['textAlign', 'str'],
  ['marginLeft', 'num'],
  ['paddingInlineEnd', 'num'],
  ['left', 'num'],
  ['insetInlineStart', 'num'],
  ['borderStartStartRadius', 'num'],
  ['borderTopRightRadius', 'num'],
  ['flex', 'num'],
  ['float', 'rtl'],
  ['textAlign', 'rtl'],
  ['clear', 'rtl'],
  ['boxShadow', 'shadow'],
  ['textShadow', 'shadow'],
  ['cursor', 'cursor'],
  ['transform', 'xform'],
  ['backgroundPosition', 'bgpos'],
  ['margin', 'shorthand'],
  ['padding', 'shorthand'],
  ['borderWidth', 'shorthand'],
  ['inset', 'shorthand'],
  ['marginInline', 'shorthand'],
  ['borderColor', 'shorthand'],
  ['gridArea', 'shorthand'],
  ['transitionProperty', 'str'],
  ['willChange', 'str'],
];
const SPECIAL = {
  rtl: ['start', 'end', 'left', 'right', 'inline-start', 'inline-end', 'none'],
  shadow: ['1px 2px 3px red', '-1px 0 red, 2px 0 blue', 'none', 'inset 0 0 0 1px rgba(0,0,0,.1)', '0 0 0 var(--x)'],
  cursor: ['e-resize', 'w-resize', 'ne-resize', 'nwse-resize', 'pointer', 'col-resize'],
  xform: ['translateX(10px)', 'rotate(5deg) translate(1px, 2px)', 'scale(-1, 1)', 'translate3d(1px,0,0)', 'none'],
  bgpos: ['left top', 'right 10px center', '10% 20%', 'left', 'right', 'center'],
  shorthand: ['1px 2px', '1px 2px 3px 4px', 0, '1px auto', '0 0 0 1px', 'red blue', '1 / 2 / 3 / 4', '1px var(--x)'],
};

function value(R, S, ctx, t, depth) {
  if (SPECIAL[t] && R.chance(0.7)) {
    const v = R.pick(SPECIAL[t]);
    if (R.chance(0.15) && depth < 1) return `{ default: ${js(v)}, ':hover': ${js(R.pick(SPECIAL[t]))} }`;
    return js(v);
  }
  if (SPECIAL[t]) t = 'str';
  const r = R.int(12);
  if (r === 0 && ctx.theme) {
    const t2 = ctx.theme;
    const vk = Object.keys(t2.vars);
    const name = R.pick(vk);
    ctx.usedTheme = true;
    return t2.nested ? `${t2.local}.button[${js(name)}]` : IDENT.test(name) && R.chance(0.7) ? `${t2.local}.${name}` : `${t2.local}[${js(name)}]`;
  }
  if (r === 1 && ctx.theme && ctx.theme.constsName) {
    ctx.usedTheme = true;
    return ctx.theme.nested && ctx.theme.constsNested ? `${ctx.theme.constsLocal}.size.s` : `${ctx.theme.constsLocal}.${R.pick(['accent', 'n'])}`;
  }
  if (r === 2) return R.chance(0.8) ? 'null' : 'undefined';
  if (r === 3 && depth < 1) {
    // fallback array or firstThatWorks
    if (R.chance(0.5)) return `[${value(R, S, ctx, t, depth + 1)}, ${value(R, S, ctx, t, depth + 1)}]`;
    ctx.tags.push('api:firstThatWorks');
    return `${ctx.api('firstThatWorks')}(${value(R, S, ctx, t, depth + 1)}, ${value(R, S, ctx, t, depth + 1)})`;
  }
  if (r === 4 && depth < 1) {
    // conditions
    const keys = ['default', R.pick([':hover', ':focus-visible', '@media (max-width: 600px)', '@supports (display: grid)', '@container (min-width: 10px)', ':is(:hover, :active)', '@media (min-width: 400px) and (max-width: 800px)',
      // rarer selectors and at-rules
      '@media not all and (monochrome)', '@media screen and (min-width: 100px), print', '@supports not (display: grid)', '@container sidebar (min-width: 400px)', '@starting-style',
      ':where(.a)', ':not(:first-child)', ':nth-child(2n+1)', '[data-active]', '[dir="rtl"]', '::placeholder', '::selection', '@media (width >= 600px)', '@media (min-width: 400.5px)',
      '@media (max-width: 40em) and (orientation: landscape)', '@media (400px <= width <= 700px)', ':hover:focus', ':focus-within', '@media (-webkit-min-device-pixel-ratio: 2)'])];
    if (ctx.theme && ctx.theme.constsName && !ctx.theme.constsNested && R.chance(0.3)) keys.push(`[${ctx.theme.constsLocal}.sm]`), (ctx.usedTheme = true);
    if (R.chance(0.25)) {
      const when = R.pick(['ancestor', 'descendant', 'siblingBefore', 'siblingAfter', 'anySibling']);
      const marker = ctx.theme && ctx.theme.hasMarker && R.chance(0.5) ? `, ${ctx.theme.markerLocal}` : '';
      if (marker) ctx.usedTheme = true;
      keys.push(`[${ctx.api(`when.${when}`)}(${js(R.pick([':hover', ':focus', ':has(.x)']))}${marker})]`);
      ctx.tags.push('api:when');
    }
    // a pseudo-class inside an at-rule (or the reverse), one level down
    const nest = (k) => (R.chance(0.2) ? `{ default: ${value(R, S, ctx, t, 2)}, ${js(k.startsWith('@') ? R.pick([':hover', ':active']) : '@media (prefers-reduced-motion: reduce)')}: ${value(R, S, ctx, t, 2)} }` : value(R, S, ctx, t, depth + 1));
    return `{ ${keys.map((k) => `${k.startsWith('[') ? k : keyText(k)}: ${k === 'default' ? value(R, S, ctx, t, depth + 1) : nest(k)}`).join(', ')} }`;
  }
  if (r === 5 && ctx.params && ctx.params.length) return R.pick(ctx.params);
  return t === 'num' && R.chance(0.7) ? num(R, S, 2) : str(R, S, 2);
}

function genNamespace(R, S, ctx, dynamic) {
  const n = 1 + R.int(4);
  const parts = [];
  const used = new Set();
  for (let i = 0; i < n; i++) {
    const [p, t] = R.pick(PROPS);
    if (used.has(p)) continue;
    used.add(p);
    let k = keyText(p);
    if (R.chance(0.08)) k = `[${js(p)}]`;
    if (R.chance(0.05) && S.strs.length) k = `[${R.pick(S.strs)}]`;
    parts.push(`${k}: ${value(R, S, ctx, t, 0)}`);
  }
  if (R.chance(0.12)) {
    parts.push(`'::before': { content: ${js(R.pick(['""', "'x'", 'counter(a)']))} }`);
  }
  if (R.chance(0.06)) {
    parts.push(`animationName: ${ctx.api('keyframes')}({ from: { ${R.pick(['opacity: 0', 'marginLeft: 4', 'transform: "translateX(4px)"'])} }, to: { opacity: 1 } })`);
    ctx.tags.push('api:inlineKeyframes');
  }
  if (R.chance(0.04)) {
    parts.push(`positionTryFallbacks: ${ctx.api('positionTry')}({ left: 'anchor(right)', marginLeft: 4 })`);
    ctx.tags.push('api:inlinePositionTry');
  }
  if (S.objs.length && R.chance(0.1)) {
    parts.unshift(`...${R.pick(S.objs).name}`);
    ctx.tags.push('eval:spreadIntoNamespace');
  }
  return `{ ${parts.join(', ')} }`;
}

// ------------------------------------------------------------------------------------ program

function gen(seed, i) {
  const R = rng(seed, i);
  const tags = [];
  const o = genOptions(R, tags);
  const imp = genImport(R, o, tags);
  const syntax = R.weighted([
    [7, 'js'],
    [2, 'flow'],
    [2, 'typescript'],
  ]);
  tags.push(`syntax:${syntax}`);
  const files = [];
  const S = new Scope(R);
  const ctx = { tags, api: imp.api, theme: null, params: null };
  const head = [];
  if (syntax === 'flow') head.push(R.pick(['// @flow', '/* @flow strict */', '/**\n * @flow\n */']));
  if (R.chance(0.08)) head.push(`'use client';`);
  const imports = [];

  // theme file
  const ext = syntax === 'typescript' ? R.pick(['.tsx', '.ts', '.tsx', '.mts', '.cts']) : R.pick(['.js', '.jsx', '.mjs', '.cjs']);
  const mainRel = R.chance(0.05) ? `src/Comp onent${ext}` : `src/${R.pick(['App', 'components/Button', 'a/b/c/Deep', 'index'])}${ext}`;
  const wantTheme = R.chance(0.45);
  let theme = null;
  if (wantTheme) {
    theme = genThemeFile(R, imp, o, tags, require('node:path').posix.dirname(mainRel));
    files.push({ path: theme.path, code: theme.code }, ...theme.extraFiles);
    theme.local = R.chance(0.2) ? `${theme.varsName}Alias` : theme.varsName;
    theme.constsLocal = 'consts';
    theme.markerLocal = 'marker';
    theme.constsNested = /defineConstsNested/.test(theme.code);
    const specs = [theme.local === theme.varsName ? theme.varsName : `${theme.varsName} as ${theme.local}`];
    if (theme.constsName) specs.push('consts');
    if (theme.hasMarker) specs.push('marker');
    imports.push(R.chance(0.85) ? `import { ${specs.join(', ')} } from ${js(theme.importSpec)};` : `const { ${specs.map((s) => s.replace(' as ', ': ')).join(', ')} } = require(${js(theme.importSpec)});`);
    ctx.theme = theme;
    tags.push('theme');
  }
  if (R.chance(0.08)) files.push({ path: 'package.json', code: js({ name: R.pick(['app', '@scope/app', 'ü-app']), version: '1.0.0' }), noCompile: true });
  else files.push({ path: 'package.json', code: js({ name: 'fuzz2-app' }), noCompile: true });

  genLocals(R, S, tags);
  const body = [];
  const created = [];
  const nCreates = 1 + R.int(3);
  for (let c = 0; c < nCreates; c++) {
    const name = c === 0 ? 'styles' : S.fresh('st');
    const nsList = [];
    const nn = 1 + R.int(3);
    const entries = [];
    for (let k = 0; k < nn; k++) {
      const nsName = R.pick(['root', 'a', 'b', 'active', 'my-ns', 'default', '0', 'x1']) + (k ? k : '');
      if (nsList.some((x) => x.name === nsName)) continue;
      const dynamic = R.chance(0.2);
      if (dynamic) {
        const params = R.chance(0.5) ? ['v'] : ['v', 'w'];
        const typed = syntax !== 'js' && R.chance(0.5);
        const ps = params.map((p) => (typed ? `${p}: ${R.pick(['number', 'string', 'any'])}` : p));
        if (R.chance(0.03)) ps[ps.length - 1] += ` = ${R.pick(['1', "'red'"])}`;
        ctx.params = params;
        entries.push(`${keyText(nsName)}: (${ps.join(', ')}) => (${genNamespace(R, S, ctx, true)})`);
        ctx.params = null;
        tags.push('create:dynamic');
        nsList.push({ name: nsName, dynamic: params.length });
      } else {
        entries.push(`${keyText(nsName)}: ${genNamespace(R, S, ctx, false)}`);
        nsList.push({ name: nsName, dynamic: 0 });
      }
    }
    const exp = R.chance(0.4) ? 'export ' : '';
    const call = `${imp.api('create')}({ ${entries.join(', ')} })`;
    // How the declaration is written: plain, with type syntax around it, `let`, or with another
    // declarator in the same statement.
    const shape = R.weighted([
      [12, 'plain'],
      [syntax === 'typescript' ? 2 : 0, 'asConst'],
      [syntax === 'typescript' ? 1 : 0, 'satisfies'],
      [syntax === 'typescript' ? 1 : 0, 'annotated'],
      [syntax === 'flow' ? 2 : 0, 'flowAnnotated'],
      [syntax === 'flow' ? 1 : 0, 'flowCast'],
      [1, 'let'],
      [1, 'twoDeclarators'],
      [1, 'paren'],
    ]);
    if (shape !== 'plain') tags.push(`decl:${shape}`);
    const decl = {
      plain: `${exp}const ${name} = ${call};`,
      asConst: `${exp}const ${name} = ${call} as const;`,
      satisfies: `${exp}const ${name} = ${call} satisfies Record<string, unknown>;`,
      annotated: `${exp}const ${name}: Record<string, any> = ${call};`,
      flowAnnotated: `${exp}const ${name}: StyleXStyles<> = ${call};`,
      flowCast: `${exp}const ${name} = (${call}: any);`,
      let: `${exp}let ${name} = ${call};`,
      twoDeclarators: `${exp}const ${name}Extra = 1, ${name} = ${call};`,
      paren: `${exp}const ${name} = (${call});`,
    }[shape];
    body.push(decl);
    created.push({ name, nsList, exported: !!exp });
  }

  // other APIs
  if (R.chance(0.2)) {
    body.push(`const kf = ${imp.api('keyframes')}({ '0%': { opacity: ${num(R, S, 1)} }, '100%': { opacity: 1, transform: ${str(R, S, 1)} } });`);
    body.push(`export const anim = ${imp.api('create')}({ x: { animationName: kf, animationDuration: '1s' } });`);
    tags.push('api:keyframes');
  }
  if (R.chance(0.1)) {
    body.push(`const pt = ${imp.api('positionTry')}({ positionAnchor: '--a', top: 'anchor(bottom)', width: ${num(R, S, 1)} });`);
    body.push(`export const ptStyles = ${imp.api('create')}({ x: { positionTryFallbacks: pt } });`);
    tags.push('api:positionTry');
  }
  if (R.chance(0.08)) {
    body.push(`export const vt = ${imp.api('viewTransitionClass')}({ group: { transitionDuration: '1s' }, old: { opacity: 0 } });`);
    tags.push('api:viewTransitionClass');
  }
  if (theme && R.chance(0.5)) {
    const keys = Object.keys(theme.vars);
    const picks = keys.filter(() => R.chance(0.7));
    const val = () => (R.chance(0.3) ? `{ default: ${js(R.pick(['green', '2px']))}, '@media (max-width: 400px)': ${js(R.pick(['lime', '1px']))} }` : R.chance(0.5) ? js(R.pick(['green', '2px', '0'])) : num(R, S, 1));
    if (theme.nested) {
      body.push(`export const themeB = ${imp.api('unstable_createThemeNested')}(${theme.local}, { button: { ${picks.map((k) => `${keyText(k)}: ${val()}`).join(', ')} } });`);
      tags.push('api:createThemeNested');
    } else {
      body.push(`export const themeB = ${imp.api('createTheme')}(${theme.local}, { ${picks.map((k) => `${R.chance(0.2) ? `[${js(k)}]` : keyText(k)}: ${val()}`).join(', ')} });`);
      tags.push('api:createTheme');
    }
    ctx.usedTheme = true;
  }
  if (theme && theme.hasMarker && R.chance(0.3)) {
    body.push(`export const m = ${imp.api('defaultMarker')}();`);
    tags.push('api:defaultMarker');
  }
  if (R.chance(0.08)) {
    // a theme API in a non-.stylex file is an error in Babel
    body.push(`export const local = ${imp.api('defineVars')}({ c: 'red' });`);
    tags.push('invalid:defineVarsOutsideStylexFile');
  }
  if (R.chance(0.3) && o.env) {
    const use = o.env.scale
      ? R.pick([`${imp.api('env')}.scale(${num(R, S, 1)})`, `${imp.api('env')}.brand`, `${imp.api('env')}.theme.primary`])
      : o.env.pick
        ? `${imp.api('env')}.pick(${num(R, S, 1)}, ${num(R, S, 1)})`
        : `${imp.api('env')}.${R.pick(['brand', 'theme.primary', 'missing', 'list[1]', 'size'])}`;
    body.push(`export const envStyles = ${imp.api('create')}({ e: { ${R.pick(['color', 'width', 'margin'])}: ${use} } });`);
    tags.push('api:env');
  }

  // uses
  const ref = () => {
    const c = R.pick(created);
    const ns = R.pick(c.nsList);
    const form = R.weighted([
      [14, 'dot'],
      [3, 'string'],
      [1, 'constKey'],
      [1, 'optional'],
      [1, 'missing'],
      [1, 'dynamicKey'],
    ]);
    let acc = IDENT.test(ns.name) && form === 'dot' ? `${c.name}.${ns.name}` : `${c.name}[${js(ns.name)}]`;
    if (form === 'constKey') {
      const k = S.fresh('k');
      S.decls.push(`const ${k} = ${js(ns.name)};`);
      acc = `${c.name}[${k}]`;
    } else if (form === 'optional') acc = IDENT.test(ns.name) ? `${c.name}?.${ns.name}` : `${c.name}?.[${js(ns.name)}]`;
    else if (form === 'missing') acc = `${c.name}.${R.pick(['missing', 'nope'])}`;
    else if (form === 'dynamicKey') acc = `${c.name}[props.k]`;
    if (form !== 'dot' && form !== 'string') ctx.tags.push(`use:${form}`);
    if (ns.dynamic) return `${acc}(${Array.from({ length: ns.dynamic }, () => (R.chance(0.5) ? num(R, S, 1) : 'props.v')).join(', ')})`;
    return acc;
  };
  const arg = () =>
    R.weighted([
      [5, ref()],
      [2, `props.on && ${ref()}`],
      [1, `props.on ? ${ref()} : ${ref()}`],
      [1, `[${ref()}, ${ref()}]`],
      [1, R.pick(['null', 'false', 'undefined'])],
      [1, `${R.pick(['true', 'false', '1 > 0'])} && ${ref()}`],
      [1, `[[${ref()}, props.on && ${ref()}], ${ref()}]`],
      [1, `props.on ? [${ref()}, ${ref()}] : null`],
      [1, `props.a ? ${ref()} : props.b ? ${ref()} : undefined`],
      [1, `props.on || ${ref()}`],
      [1, `props.style`],
      [1, R.pick([`{ color: 'red' }`, `{ opacity: 0.5, '--v': 'x' }`, `{ marginTop: null }`, `{ width: undefined, height: 4 }`])],
      [1, `...[${ref()}]`],
    ]);
  const nUses = R.int(4);
  const fnBody = [];
  for (let u = 0; u < nUses; u++) {
    const call = R.chance(0.15) ? 'attrs' : 'props';
    const args = Array.from({ length: 1 + R.int(3) }, arg).join(', ');
    if (R.chance(0.3)) fnBody.push(`  const p${u} = <div {...${imp.api(call)}(${args})} />;`);
    else fnBody.push(`  const p${u} = ${imp.api(call)}(${args});`);
  }
  if (R.chance(0.04)) o.sxPropName = false;
  if (R.chance(0.1)) {
    o.sxPropName = R.pick(['sx', 'css']);
    fnBody.push(`  const j = <span ${o.sxPropName}={[${ref()}, props.on && ${ref()}]} />;`);
    tags.push('use:sxProp');
  }
  if (fnBody.length) {
    const typedProps = syntax === 'typescript' ? ': { on?: boolean; v?: number }' : syntax === 'flow' ? ': { on?: boolean, v?: number }' : '';
    body.push(`export function Component(props${typedProps}) {\n${fnBody.join('\n')}\n  return [${fnBody.map((_, k) => (fnBody[k].includes('const j') ? 'j' : `p${k}`)).join(', ')}];\n}`);
  }
  for (const c of created) if (!c.exported && R.chance(0.3)) body.push(`export { ${c.name} };`);
  if (R.chance(0.1)) body.push(`export default ${created[0].name};`);

  // TS and Flow decorations around values
  let declsText = S.decls.join('\n');
  if (syntax === 'typescript' && R.chance(0.5)) {
    declsText = declsText.replace(/^const (o\d+) = (\{.*\});$/m, (_, n, v) => `const ${n} = ${v} as const;`).replace(/^const (n\d+) = (.*);$/m, (_, n, v) => `const ${n}: number = ${v};`);
    if (R.chance(0.3)) declsText = declsText.replace(/^const (s\d+) = (.*);$/m, (_, n, v) => `const ${n} = (${v}) satisfies string;`);
    tags.push('ts:annotations');
  }
  if (syntax === 'flow' && R.chance(0.5)) {
    declsText = declsText.replace(/^const (n\d+) = (.*);$/m, (_, n, v) => `const ${n}: number = ${v};`).replace(/^const (s\d+) = (.*);$/m, (_, n, v) => `const ${n} = (${v}: string);`);
    tags.push('flow:annotations');
  }
  if (R.chance(0.15)) {
    // shadowing: an inner binding with the StyleX namespace's name
    if (imp.ns) body.push(`function shadow(${imp.ns}) { return ${imp.ns}.create({ x: 1 }); }`), tags.push('import:shadowed');
  }
  if (R.chance(0.15)) {
    // a styles variable shadowed where props() reads it
    const c = R.pick(created);
    const ns = R.pick(c.nsList);
    const acc = IDENT.test(ns.name) ? `${c.name}.${ns.name}` : `${c.name}[${js(ns.name)}]`;
    body.push(
      R.pick([
        `export function useShadow(${c.name}) { return ${imp.api('props')}(${acc}); }`,
        `export function useShadow2() { const ${c.name} = { ${keyText(ns.name)}: { color: 'x', $$css: true } }; return ${imp.api('props')}(${acc}); }`,
        `export const useShadow3 = (${c.name} = {}) => ${imp.api('props')}(${acc});`,
        `export function useShadow4() { { let ${c.name}; } return ${imp.api('props')}(${acc}); }`,
      ]),
    );
    tags.push('scope:shadowedStyles');
  }
  if (R.chance(0.08) && !imp.named && imp.from === '@stylexjs/stylex') {
    // a second import of StyleX, named
    imports.push(`import { props as props2, create as create2 } from '@stylexjs/stylex';`);
    body.push(`export const extra = create2({ q: { color: 'teal' } });`, `export const extraProps = props2(extra.q, ${created[0].name}.${IDENT.test(created[0].nsList[0].name) ? created[0].nsList[0].name : 'x'});`);
    tags.push('import:second');
  }
  // The file already imports the runtime-injection module (Babel merges into the first value
  // import of it).
  let rtImport = null;
  if (o.runtimeInjection && R.chance(0.25)) {
    const rt = o.runtimeInjection === true ? '@stylexjs/stylex/lib/stylex-inject' : typeof o.runtimeInjection === 'string' ? o.runtimeInjection : o.runtimeInjection.from;
    rtImport = R.pick([
      `import rtDefault from ${js(rt)};`,
      `import { rtNamed } from ${js(rt)};`,
      `import rtDefault, { rtNamed } from ${js(rt)};`,
      `import ${js(rt)};`,
      `import * as rtAll from ${js(rt)};`,
      syntax === 'flow' ? `import { type RtType } from ${js(rt)};` : `import type { RtType } from ${js(rt)};`,
    ]);
    tags.push('rt:existingImport');
  }
  const first = rtImport && R.chance(0.7) ? [rtImport, imp.text] : [imp.text, rtImport];
  const code = [...head, ...first, ...imports, declsText, ...body].filter(Boolean).join('\n') + '\n';
  const filename = `$ROOT/${mainRel}`;
  if (ext === '.ts' && /<div|<span/.test(code)) {
    // TSX syntax in a .ts file is a parse error; rename
    return { code, filename: filename.replace(/\.ts$/, '.tsx'), options: o, syntax: syntax === 'js' ? 'flow' : syntax, files, tags, strictParse: true };
  }
  return { code, filename, options: o, syntax: syntax === 'js' ? 'flow' : syntax, files, tags, strictParse: true };
}

module.exports = { gen };
