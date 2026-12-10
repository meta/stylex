// Folding Math functions gives exactly what this Node computes. V8 runs its own fdlibm ports
// for them, and how Node was compiled changes some last digits (fused multiply-adds on macOS
// arm64): oxs then asks Node.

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

const lit = (x) => (Object.is(x, -0) ? '-0' : String(x));

// Folds `Math[name](...args)` for every argument list in one create() call, as content strings,
// and lists the calls whose folded value is not what this Node computes.
function check(compile, name, calls) {
  let body = '';
  calls.forEach((args, i) => {
    body += `k${i}: {content: '"' + String(Math.${name}(${args.map(lit).join(', ')})) + '"'},\n`;
  });
  let r;
  try {
    r = compile(H + `export const s = stylex.create({${body}});\n`);
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0] };
  }
  const got = new Set(r.metadata.stylex.map((x) => (/content:"([^"]*)"/.exec(x[1].ltr) || [])[1]));
  const bad = calls.filter((args) => !got.has(String(Math[name](...args)))).map((args) => `Math.${name}(${args.map(lit).join(', ')})`);
  return { total: calls.length, mismatches: bad.length, examples: bad.slice(0, 5) };
}

// Inputs across each function's range, and ones where fused and plain builds differ.
function inputs(seed) {
  const r = rng(seed);
  const out = [432.4793961414104, -0.5405037078377901, -0.4894529483520671, 0.5047234789070592, 5.8900132567797385, 351.10156314498477, 4.709829090357662, -0.3036814240308989, 0.999999842921702, 0.9999995766312844];
  for (let i = 0; i < 300; i++) {
    const u = r();
    switch (i % 5) {
      case 0: out.push(u * 2 - 1); break;
      case 1: out.push((u - 0.5) * 20); break;
      case 2: out.push((u - 0.5) * 2000); break;
      case 3: out.push(1 + (u - 0.5) * 1e-3); break;
      default: out.push((u < 0.5 ? -1 : 1) * 10 ** (r() * 40 - 20));
    }
  }
  return out;
}

const UNARY = ['acos', 'acosh', 'asin', 'asinh', 'atan', 'atanh', 'cbrt', 'cos', 'cosh', 'exp', 'expm1', 'log', 'log10', 'log1p', 'log2', 'sin', 'sinh', 'tan', 'tanh'];

module.exports = {
  ...Object.fromEntries(UNARY.map((name, i) => [name, (compile) => check(compile, name, inputs(i + 1).map((x) => [x]))])),
  atan2(compile) {
    const xs = inputs(99);
    return check(compile, 'atan2', xs.map((x, i) => [x, xs[(i * 7 + 3) % xs.length]]));
  },
};
