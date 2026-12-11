// State that outlives one transform: the compiler cache, cached file reads and option objects
// reused or changed between files. Each case compiles more than once in one process.

const H = "import * as stylex from '@stylexjs/stylex';\n";
const css = (r) => r.metadata.stylex.map((x) => x[1].ltr).join(' ');

module.exports = {
  // 0 and -0 are different env values, so they need different compilers.
  'env-negative-zero'(compile) {
    const code = H + "export const s = stylex.create({a: {width: Object.is(stylex.env.z, -0) ? '1px' : '2px'}});\n";
    return [0, -0, 0].map((z) => css(compile(code, { env: { z } })));
  },
};
