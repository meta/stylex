// Folded numbers are spelled as JS `String(number)` spells them, ties included
// (107481655713812.125 is "107481655713812.12").

const H = "import * as stylex from '@stylexjs/stylex';\n";

function rng(seed) {
  let s = seed >>> 0;
  return () => {
    s ^= s << 13;
    s >>>= 0;
    s ^= s >>> 17;
    s ^= s << 5;
    s >>>= 0;
    return s / 4294967296;
  };
}

function spell(compile, exprs) {
  let body = '';
  exprs.forEach((e, i) => {
    body += `k${i}: {content: '"' + String(${e}) + '"'},\n`;
  });
  try {
    const r = compile(H + `export const s = stylex.create({${body}});\n`);
    const got = new Set(r.metadata.stylex.map((x) => (/content:"([^"]*)"/.exec(x[1].ltr) || [])[1]));
    // eslint-disable-next-line no-new-func
    const bad = exprs.filter((e) => !got.has(String(Function(`return (${e});`)())));
    return { total: exprs.length, mismatches: bad.length, examples: bad.slice(0, 5) };
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0] };
  }
}

module.exports = {
  ties(compile) {
    // Doubles exactly halfway between two shortest spellings.
    const r = rng(7);
    const exprs = ['107481655713812.125', '263750407153933.125', '915253338898542.25', '0.5e-323', '5e-324', '1.5e300'];
    for (let i = 0; i < 1000; i++) {
      const e = 40 + Math.floor(r() * 10);
      const m = Math.floor(r() * 2 ** 20) * 2 + 1;
      exprs.push(String((m * 2 ** e) / 2 ** 55));
    }
    // Times one, so the value is computed rather than copied from the literal.
    return spell(compile, exprs.map((e) => `${e} * 1`));
  },
  quotients(compile) {
    const r = rng(8);
    const exprs = [];
    for (let i = 0; i < 1500; i++) exprs.push(`${Math.floor(r() * 1e6)} / ${1 + Math.floor(r() * 1e4)}`);
    return spell(compile, exprs);
  },
  products(compile) {
    const r = rng(9);
    const exprs = [];
    for (let i = 0; i < 1500; i++) exprs.push(`${(r() * 1e8).toFixed(3)} * ${(r() * 1e8).toFixed(3)}`);
    return spell(compile, exprs);
  },
};
