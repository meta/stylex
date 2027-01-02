// Values that cross the host boundary behave like the live JS values Babel evaluates.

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
  'regexp-from-env'(compile) {
    return [
      ["replace(stylex.env.re, 'b')", /r/],
      ["replace(stylex.env.re, (m, capture, i) => capture.toUpperCase() + i)", /(r)/],
      ["replaceAll(stylex.env.re, 'b')", /r/g],
      ["replaceAll(stylex.env.re, 'b')", /r/],
      ["split(stylex.env.re).join('-')", /(e)/],
      ...['includes', 'startsWith', 'endsWith'].map((method) => [`${method}(stylex.env.re)`, /r/]),
    ].map(([expr, re]) => out(compile, `export const s = stylex.create({a: {content: String('red'.${expr})}});`, { re }));
  },
  'array-from-iterable'(compile) {
    return [new Set([2, 3]), new Map([['x', 1], ['y', 2]]), new Uint8Array([4, 5])].map((data) =>
      out(compile, `export const s = stylex.create({a: {
        width: Array.from(stylex.env.data).length,
        content: Array.from(stylex.env.data, (x, i) => x + i).join(),
      }});`, { data }),
    );
  },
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
  'sparse-array-from-host'(compile) {
    return out(compile, 'export const s = stylex.create({a: {width: Object.keys(stylex.env.get()).length}});\n', {
      get: () => [, undefined],
    });
  },
  'sparse-array-options-cache'(compile) {
    const code = 'export const s = stylex.create({a: {width: Object.keys(stylex.env.values).length}});\n';
    return [Array(2), [undefined, undefined], Array(2)].map((values) => out(compile, code, { values }));
  },
  'sparse-array-to-host'(compile) {
    return out(compile, 'export const s = stylex.create({a: {width: stylex.env.count(Array(2).concat(undefined))}});\n', {
      count: (a) => Object.keys(a).length,
    });
  },
  'host-object-identity'(compile) {
    const m = new Map();
    return out(compile, "export const s = stylex.create({a: {color: stylex.env.m === stylex.env.m ? 'red' : 'blue'}});\n", { m });
  },
};
