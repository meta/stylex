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
  'arrow-argument'(compile) {
    return out(compile, H + 'export const s = stylex.create({a: {width: stylex.env.f((x) => x * 2)}});\n', {
      env: { f: (g) => `${g(3)}px` },
    });
  },
  'arrow-is-a-function'(compile) {
    return out(compile, H + 'export const s = stylex.create({a: {content: stylex.env.f((x) => x)}});\n', {
      env: { f: (g) => `"${typeof g}:${g.length}"` },
    });
  },
  'arrow-capturing-a-constant'(compile) {
    return out(compile, H + 'const k = 4;\nexport const s = stylex.create({a: {width: stylex.env.f((x) => x * k)}});\n', {
      env: { f: (g) => `${g(3)}px` },
    });
  },
  'arrow-with-two-parameters'(compile) {
    return out(compile, H + "export const s = stylex.create({a: {content: stylex.env.f((a, b) => a + '-' + b)}});\n", {
      env: { f: (g) => `"${g('x', 'y')}"` },
    });
  },
  'arrow-calling-env'(compile) {
    return out(compile, H + 'export const s = stylex.create({a: {width: stylex.env.f((x) => stylex.env.g(x) + 1)}});\n', {
      env: { f: (h) => `${h(2)}px`, g: (x) => x * 10 },
    });
  },
  'arrow-in-an-object'(compile) {
    return out(compile, H + 'export const s = stylex.create({a: {width: stylex.env.f({fn: (x) => x + 1})}});\n', {
      env: { f: (o) => `${o.fn(1)}px` },
    });
  },
  'arrow-in-an-array'(compile) {
    return out(compile, H + "export const s = stylex.create({a: {color: stylex.env.f([(x) => x, () => 'red'])}});\n", {
      env: { f: (a) => a[1]() },
    });
  },
  'arrow-returned-and-called'(compile) {
    return out(compile, H + 'export const s = stylex.create({a: {width: stylex.env.id((x) => x + 1)(4)}});\n', {
      env: { id: (g) => g },
    });
  },
  'arrow-given-objects'(compile) {
    return out(compile, H + "export const s = stylex.create({a: {color: stylex.env.f((o) => o.c[1])}});\n", {
      env: { f: (g) => g({ c: ['blue', 'red'] }) },
    });
  },
  'arrow-called-twice'(compile) {
    return out(compile, H + 'export const s = stylex.create({a: {width: stylex.env.f((x) => x * x)}});\n', {
      env: { f: (g) => `${g(2) + g(3)}px` },
    });
  },
  'arrow-that-deopts'(compile) {
    return out(compile, H + 'export const s = stylex.create({a: {width: stylex.env.f((x) => unknown(x))}});\n', {
      env: { f: (g) => `${g(1)}px` },
    });
  },
  'arrow-throw-caught-by-callback'(compile) {
    return out(compile, H + 'export const s = stylex.create({a: {width: stylex.env.f((x) => unknown(x))}});\n', {
      env: {
        f: (g) => {
          try {
            return `${g(1)}px`;
          } catch {
            return '7px';
          }
        },
      },
    });
  },
  'arrow-in-nested-callbacks'(compile) {
    return out(compile, H + 'export const s = stylex.create({a: {width: stylex.env.f((x) => stylex.env.f2((y) => x + y))}});\n', {
      env: { f: (g) => `${g(1)}px`, f2: (h) => h(5) },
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
  'arrow-env-throw-caught-by-callback'(compile) {
    return out(compile, H + 'export const s = stylex.create({a: {width: stylex.env.f((x) => stylex.env.g(x))}});\n', {
      env: {
        f: (h) => {
          try {
            return `${h(2)}px`;
          } catch (e) {
            return `${e.message.length}px`;
          }
        },
        g: () => {
          throw new Error('abc');
        },
      },
    });
  },
  'same-arrow-twice-is-the-same-function'(compile) {
    return out(compile, H + 'const a = () => 1;\nexport const s = stylex.create({a: {content: stylex.env.same(a, a), color: stylex.env.same(a, () => 1)}});\n', {
      env: { same: (x, y) => `"${x === y}"` },
    });
  },
  'env-function-handed-back-is-the-same'(compile) {
    const g = () => 1;
    return out(compile, H + 'export const s = stylex.create({a: {content: stylex.env.same(stylex.env.g, stylex.env.g)}});\n', {
      env: { g, same: (x, y) => `"${x === y && x === g}"` },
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
