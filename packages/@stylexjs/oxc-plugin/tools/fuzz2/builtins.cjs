#!/usr/bin/env node
// Built-in call fuzzer: random calls to the JS built-ins Babel's evaluator can reach (Math,
// Number, parseInt/parseFloat, string and array methods, coercions), each folded into a
// `create()` value and compared with the Babel plugin through tools/fuzz2/differ.cjs. It checks
// the evaluator's arithmetic and string results digit for digit, which whole-program fuzzing
// reaches only rarely.
//
//   node tools/fuzz2/builtins.cjs --seed S [--count N] [--oxs-pkg DIR] [--json FILE]

'use strict';

const path = require('node:path');
const fs = require('node:fs');
const { createDiffer, NOT_COMPARED, PASS } = require('./differ.cjs');

const argv = process.argv.slice(2);
const arg = (name, dflt) => {
  const i = argv.indexOf(name);
  return i >= 0 ? argv[i + 1] : dflt;
};
const seed = String(arg('--seed', 'builtins'));
const count = Number(arg('--count', 3000));
const pkg = path.resolve(__dirname, '../..');

// A small seeded generator (mulberry32 over a string hash), separate from gen.cjs.
let h = 2166136261;
for (const c of seed) h = Math.imul(h ^ c.charCodeAt(0), 16777619);
let st = h >>> 0;
const rnd = () => {
  st = (st + 0x6d2b79f5) >>> 0;
  let t = st;
  t = Math.imul(t ^ (t >>> 15), t | 1);
  t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};
const pick = (a) => a[Math.floor(rnd() * a.length)];

const SPECIAL = ['0', '-0', '1', '-1', '0.5', '-0.5', '2.5', '-2.5', 'NaN', 'Infinity', '-Infinity', '2 ** 53', '1e21', '1e-7', '5e-324', '1e308', '0.1', '1 / 3'];
const num = () => {
  const k = rnd();
  if (k < 0.2) return pick(SPECIAL);
  if (k < 0.5) return String((rnd() - 0.5) * 20);
  if (k < 0.7) return String((rnd() - 0.5) * 10 ** Math.floor(rnd() * 30 - 10));
  if (k < 0.85) return String(Math.floor(rnd() * 1e6) / 2 ** Math.floor(rnd() * 8));
  return String(rnd());
};
const STRS = ['""', '"abc"', '" a b "', '"10px"', '"1e3"', '"0x1f"', '"é"', '"😀x"', '"a-b-c"', '"ABC"', '"  12.5em"', '"-0"', '"Infinity"', '"0b11"'];
const MATH1 = ['abs', 'acos', 'acosh', 'asin', 'asinh', 'atan', 'atanh', 'cbrt', 'ceil', 'clz32', 'cos', 'cosh', 'exp', 'expm1', 'floor', 'fround', 'log', 'log10', 'log1p', 'log2', 'round', 'sign', 'sin', 'sinh', 'sqrt', 'tan', 'tanh', 'trunc'];

function expr() {
  const k = rnd();
  if (k < 0.35) {
    const f = pick(MATH1);
    // keep inverse functions mostly in their domain
    const v = /^a(cos|sin|tanh)$/.test(f) && rnd() < 0.8 ? String(rnd() * 2 - 1) : num();
    return `Math.${f}(${v})`;
  }
  if (k < 0.45) return `Math.${pick(['max', 'min', 'pow', 'atan2', 'hypot', 'imul'])}(${num()}, ${num()})`;
  if (k < 0.55) return `(${num()} * 1).${pick(['toFixed', 'toPrecision', 'toString'])}(${pick(['', '0', '1', '2', '5', '10', '16', '20', '36'])})`;
  if (k < 0.62) return `${pick(['parseInt', 'parseFloat', 'Number', 'Number.parseFloat'])}(${pick(STRS.concat([num()]))})`;
  if (k < 0.66) return `parseInt(${pick(STRS)}, ${pick(['2', '16', '36', '0', '10'])})`;
  if (k < 0.8) {
    const m = pick(['at', 'charAt', 'charCodeAt', 'codePointAt', 'padStart', 'padEnd', 'repeat', 'slice', 'substring', 'substr', 'indexOf', 'lastIndexOf', 'includes', 'startsWith', 'endsWith', 'split', 'concat', 'toUpperCase', 'toLowerCase', 'trim', 'replaceAll']);
    const args = [pick(['0', '1', '-1', '2', '3']), pick(STRS)].slice(0, Math.floor(rnd() * 3));
    return `${pick(STRS)}.${m}(${args.join(', ')})`;
  }
  if (k < 0.9) {
    const m = pick(['at', 'indexOf', 'includes', 'slice', 'join', 'concat', 'flat', 'toReversed', 'toSorted', 'with', 'toSpliced', 'fill']);
    return `[${num()}, ${num()}, ${pick(STRS)}].${m}(${[pick(['0', '1', '-1', '2']), pick(['0', '1', '"-"'])].slice(0, Math.floor(rnd() * 3)).join(', ')})`;
  }
  return `${pick(['+', '-', '~', '!'])}(${pick(STRS.concat([num(), '[]', '[1]', 'null', 'true']))})`;
}

const differ = createDiffer({ pkg, oxsPkg: arg('--oxs-pkg') ? path.resolve(arg('--oxs-pkg')) : undefined });
const out = { seed, count, compared: 0, same: 0, against: [] };
for (let i = 0; i < count; i++) {
  const e = expr();
  const c = {
    code: `import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({ a: { content: String(${e}) } });\n`,
    filename: '/fuzz2/builtins.js',
    options: {},
  };
  const r = differ.evaluate(c);
  if (NOT_COMPARED.has(r.primary)) continue;
  out.compared++;
  if (PASS.has(r.primary)) out.same++;
  else out.against.push({ i, expr: e, primary: r.primary, detail: r.detail });
}
const pct = out.compared ? ((100 * out.same) / out.compared).toFixed(3) : '0';
console.log(`builtins seed ${seed}: ${out.same}/${out.compared} same (${pct}%), ${out.against.length} against`);
for (const a of out.against.slice(0, 15)) console.log(`  ${a.expr}  ${a.primary} ${JSON.stringify(a.detail).slice(0, 160)}`);
if (arg('--json')) fs.writeFileSync(arg('--json'), JSON.stringify(out, null, 1) + '\n');
