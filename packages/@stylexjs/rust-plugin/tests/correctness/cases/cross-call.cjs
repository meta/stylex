// State that outlives one transform: the compiler cache, cached file reads and option objects
// reused or changed between files. Each case compiles more than once in one process.

const H = "import * as stylex from '@stylexjs/stylex';\n";
const css = (r) => r.metadata.stylex.map((x) => x[1].ltr).join(' ');
function tryCss(compile, code, opts) {
  try {
    return css(compile(code, opts));
  } catch (e) {
    // Babel puts the file name first.
    return `threw: ${String(e.message).split('\n')[0].replace(/^.*a\.js: /, '')}`;
  }
}

module.exports = {
  // 0 and -0 are different env values, so they need different compilers.
  'env-negative-zero'(compile) {
    const code = H + "export const s = stylex.create({a: {width: Object.is(stylex.env.z, -0) ? '1px' : '2px'}});\n";
    return [0, -0, 0].map((z) => css(compile(code, { env: { z } })));
  },

  // A value nested deep in env, changed in place between files.
  'deep-env-changed-in-place'(compile) {
    const env = { t: { a: { b: { c: { d: { e: { f: { color: 'red' } } } } } } } };
    const opts = { env };
    const code = H + 'export const s = stylex.create({x: {color: stylex.env.t.a.b.c.d.e.f.color}});\n';
    const seen = [css(compile(code, opts))];
    env.t.a.b.c.d.e.f.color = 'blue';
    seen.push(css(compile(code, opts)));
    return seen;
  },

  // An env object with a getter is read live, each time a file reads it.
  'env-with-getter'(compile) {
    let color = 'red';
    const env = {
      get color() {
        return color;
      },
    };
    const code = H + 'export const s = stylex.create({x: {color: stylex.env.color}});\n';
    const seen = [tryCss(compile, code, { env })];
    color = 'blue';
    seen.push(tryCss(compile, code, { env }));
    return seen;
  },
};
