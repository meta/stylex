// Values that cross the host boundary behave as the live JS values Babel evaluates: class
// instances, Maps, Dates, proxies, getters, symbols, cycles, holes and function properties.

const H = "import * as stylex from '@stylexjs/stylex';\n";

function out(compile, code, env) {
  try {
    const r = compile(H + code, { env });
    return { rules: r.metadata.stylex.map((x) => x[1].ltr) };
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

module.exports = {
  'class-instance-method'(compile) {
    class C {
      name(v) {
        return `n-${v}`;
      }
    }
    return out(compile, "export const s = stylex.create({a: {color: stylex.env.f().name('y')}});\n", { f: () => new C() });
  },
  'getter-not-read-by-keys'(compile) {
    return out(compile, "export const s = stylex.create({a: {color: Object.keys(stylex.env.get()).join('-')}});\n", {
      get: () => ({
        a: 1,
        get b() {
          throw new Error('read');
        },
      }),
    });
  },
  'symbol-typeof'(compile) {
    return out(compile, 'export const s = stylex.create({a: {width: typeof stylex.env.f()}});\n', { f: () => Symbol('x') });
  },
  'symbol-string'(compile) {
    return out(compile, 'export const s = stylex.create({a: {width: String(stylex.env.f())}});\n', { f: () => Symbol('x') });
  },
  'array-hole'(compile) {
    return out(compile, "export const s = stylex.create({a: {color: typeof stylex.env.get()[0] === 'undefined' ? 'red' : 'blue'}});\n", {
      get: () => [, 'x'],
    });
  },
  'host-object-identity'(compile) {
    const m = new Map();
    return out(compile, "export const s = stylex.create({a: {color: stylex.env.m === stylex.env.m ? 'red' : 'blue'}});\n", { m });
  },
};
