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
  'date-as-style-value'(compile) {
    return out(compile, 'export const s = stylex.create({a: {color: stylex.env.f()}});\n', { f: () => new Date(0) });
  },
  'date-in-a-namespace'(compile) {
    return out(compile, 'export const s = stylex.create({a: stylex.env.f()});\n', { f: () => ({ color: new Date(0) }) });
  },
  'map-as-style-value'(compile) {
    return out(compile, 'export const s = stylex.create({a: {color: stylex.env.f()}});\n', { f: () => new Map() });
  },
  'map-size'(compile) {
    return out(compile, "export const s = stylex.create({a: {width: stylex.env.f('x').size}});\n", { f: (k) => new Map([[k, 'red']]) });
  },
  'class-instance-method'(compile) {
    class C {
      name(v) {
        return `n-${v}`;
      }
    }
    return out(compile, "export const s = stylex.create({a: {color: stylex.env.f().name('y')}});\n", { f: () => new C() });
  },
  'class-instance-field'(compile) {
    class C {
      constructor() {
        this.color = 'red';
      }
    }
    return out(compile, 'export const s = stylex.create({a: {color: stylex.env.f().color}});\n', { f: () => new C() });
  },
  'proxy-get'(compile) {
    return out(compile, 'export const s = stylex.create({a: {color: stylex.env.get().color}});\n', {
      get: () => new Proxy({}, { get: (_, key) => (key === 'color' ? 'red' : undefined) }),
    });
  },
  'proxy-own-keys-not-called'(compile) {
    return out(compile, 'export const s = stylex.create({a: {color: stylex.env.get().color}});\n', {
      get: () =>
        new Proxy(
          { color: 'red' },
          {
            ownKeys() {
              throw new Error('ownKeys');
            },
          },
        ),
    });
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
  'unused-getter-not-read'(compile) {
    return out(compile, 'export const s = stylex.create({a: {color: stylex.env.get().used}});\n', {
      get: () => ({
        used: 'red',
        get unused() {
          throw new Error('unused getter');
        },
      }),
    });
  },
  'getter-read'(compile) {
    return out(compile, 'export const s = stylex.create({a: {color: stylex.env.get().c}});\n', {
      get: () => ({
        get c() {
          return 'blue';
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
  'cycle'(compile) {
    return out(compile, 'export const s = stylex.create({a: {color: stylex.env.f().self.self.color}});\n', {
      f: () => {
        const o = { color: 'red' };
        o.self = o;
        return o;
      },
    });
  },
  'array-hole'(compile) {
    return out(compile, "export const s = stylex.create({a: {color: typeof stylex.env.get()[0] === 'undefined' ? 'red' : 'blue'}});\n", {
      get: () => [, 'x'],
    });
  },
  'function-name'(compile) {
    return out(compile, 'export const s = stylex.create({a: {color: stylex.env.get().name}});\n', { get: () => function red() {} });
  },
  'function-length'(compile) {
    return out(compile, "export const s = stylex.create({a: {color: stylex.env.fn.length + 'px'}});\n", { fn: (a, b) => a + b });
  },
  'host-object-handed-back'(compile) {
    const m = new Map([['k', 'red']]);
    return out(compile, 'export const s = stylex.create({a: {color: stylex.env.read(stylex.env.m)}});\n', {
      m,
      read: (x) => (x === m ? x.get('k') : 'blue'),
    });
  },
  'host-object-identity'(compile) {
    const m = new Map();
    return out(compile, "export const s = stylex.create({a: {color: stylex.env.m === stylex.env.m ? 'red' : 'blue'}});\n", { m });
  },
  'plain-env-object-still-works'(compile) {
    return out(compile, 'export const s = stylex.create({a: stylex.env.theme.a, b: {color: stylex.env.theme.c[1]}});\n', {
      theme: { a: { color: 'red', width: 1 }, c: ['x', 'blue'] },
    });
  },
};
