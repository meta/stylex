// Arrow functions from the compiled file passed to `env` functions are real functions the
// callback can call while the transform runs, as with Babel.

const H = "import * as stylex from '@stylexjs/stylex';\n";

function out(compile, code, opts = {}) {
  try {
    const r = compile(code, opts);
    return { rules: r.metadata.stylex.map((x) => x[1].ltr) };
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

module.exports = {
  'arrow-in-an-array'(compile) {
    return out(compile, H + "export const s = stylex.create({a: {color: stylex.env.f([(x) => x, () => 'red'])}});\n", {
      env: { f: (a) => a[1]() },
    });
  },
  'arrow-given-objects'(compile) {
    return out(compile, H + "export const s = stylex.create({a: {color: stylex.env.f((o) => o.c[1])}});\n", {
      env: { f: (g) => g({ c: ['blue', 'red'] }) },
    });
  },
  'arrow-env-throw-passes-through'(compile) {
    const boom = new Error('inner');
    try {
      compile(H + 'export const s = stylex.create({a: {width: stylex.env.f((x) => stylex.env.g(x))}});\n', {
        env: { f: (h) => `${h(2)}px`, g: () => { throw boom; } },
      });
      return 'compiled';
    } catch (e) {
      return { same: e === boom, message: String(e.message).replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
    }
  },
  'same-arrow-twice-is-the-same-function'(compile) {
    return out(compile, H + 'const a = () => 1;\nexport const s = stylex.create({a: {content: stylex.env.same(a, a), color: stylex.env.same(a, () => 1)}});\n', {
      env: { same: (x, y) => `"${x === y}"` },
    });
  },
  'arrow-handed-back-inside-its-call'(compile) {
    return out(compile, H + 'const a = () => 1;\nexport const s = stylex.create({a: {content: stylex.env.compareInside((other) => stylex.env.same(other, other), a)}});\n', {
      env: { same: (l, r) => String(l === r), compareInside: (fn, reference) => `"${fn(reference)}"` },
    });
  },
  // Not covered: Babel's functions still work after the transform returns. oxs's throw once the
  // file has compiled, since the syntax tree is gone.
};
