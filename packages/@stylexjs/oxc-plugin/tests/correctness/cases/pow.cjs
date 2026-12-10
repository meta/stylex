// Folding `**` and `Math.pow` gives exactly what Node computes, last digit included.

const H = "import * as stylex from '@stylexjs/stylex';\n";

function rng(seed) {
  let s = seed >>> 0;
  return () => {
    // xorshift32
    s ^= s << 13;
    s >>>= 0;
    s ^= s >>> 17;
    s ^= s << 5;
    s >>>= 0;
    return s / 4294967296;
  };
}

// Folds every pair in one create() call, as content strings, and lists the pairs whose folded
// value is not what this Node computes.
function check(compile, pairs, form = (a, b) => `(${a}) ** (${b})`) {
  let body = '';
  pairs.forEach(([a, b], i) => {
    body += `k${i}: {content: '"' + String(${form(lit(a), lit(b))}) + '"'},\n`;
  });
  let r;
  try {
    r = compile(H + `export const s = stylex.create({${body}});\n`);
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0] };
  }
  const got = new Set(r.metadata.stylex.map((x) => (/content:"([^"]*)"/.exec(x[1].ltr) || [])[1]));
  const bad = pairs.filter(([a, b]) => !got.has(String(a ** b))).map(([a, b]) => `${lit(a)} ** ${lit(b)}`);
  return { total: pairs.length, mismatches: bad.length, examples: bad.slice(0, 5) };
}

// A literal that reads back as exactly `x`.
const lit = (x) => (Object.is(x, -0) ? '-0' : String(x));

const pairs = (seed, n, gen) => {
  const r = rng(seed);
  return Array.from({ length: n }, () => gen(r));
};

module.exports = {
  'decimal-bases'(compile) {
    return check(compile, pairs(1, 1500, (r) => [+(r() * 20).toFixed(3), +(r() * 16 - 4).toFixed(3)]));
  },
  'full-precision'(compile) {
    return check(compile, pairs(2, 1500, (r) => [r() * 1000, r() * 60 - 30]));
  },
  'near-one'(compile) {
    return check(compile, pairs(3, 1000, (r) => [1 + (r() - 0.5) * 1e-6, r() * 2e6 - 1e6]));
  },
  'integer-exponents'(compile) {
    return check(compile, pairs(4, 1000, (r) => [(r() - 0.5) * 40, Math.floor(r() * 80) - 40]));
  },
  'wide-range'(compile) {
    return check(compile, pairs(5, 1000, (r) => [Math.exp((r() - 0.5) * 1400), (r() - 0.5) * 4]));
  },
  'math-pow'(compile) {
    return check(compile, pairs(6, 1000, (r) => [r() * 50, r() * 10 - 5]), (a, b) => `Math.pow(${a}, ${b})`);
  },
  'special-values'(compile) {
    const v = [0, -0, 1, -1, 2, -2, 0.5, -0.5, 10, 1e-310, 1e308, Infinity, -Infinity, NaN, 1 / 3, 2 ** 52 + 1];
    const all = [];
    for (const a of v) for (const b of v) all.push([a, b]);
    const fmt = (x) => (Number.isNaN(x) ? 'NaN' : x === Infinity ? 'Infinity' : x === -Infinity ? '-Infinity' : lit(x));
    let body = '';
    all.forEach(([a, b], i) => {
      body += `k${i}: {content: '"' + String((${fmt(a)}) ** (${fmt(b)})) + '"'},\n`;
    });
    try {
      const r = compile(H + `export const s = stylex.create({${body}});\n`);
      return r.metadata.stylex.map((x) => x[1].ltr.replace(/^\.[a-z0-9]+/, '')).sort();
    } catch (e) {
      return { threw: String(e && e.message).split('\n')[0] };
    }
  },
};
