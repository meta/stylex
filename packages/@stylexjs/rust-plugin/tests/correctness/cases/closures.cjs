// Expression-bodied arrow functions evaluated in styles or passed to `env` functions.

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
  'call-apply-bind'(compile) {
    return out(compile, H + `
      const twice = n => n * 2;
      const bound = twice.bind(null);
      export const s = stylex.create({a: {
        width: twice.call(null, 3),
        height: twice.apply(null, [3]),
        top: bound(3),
        left: twice.apply(null, {length: 1, 0: 3}),
      }});
    `);
  },
  'bind-leading-parameters'(compile) {
    return out(compile, H + `
      const offset = 1;
      const scale = (factor, n) => n * factor + offset;
      const triple = scale.bind(null, 3);
      const fixed = triple.bind(null, 4);
      export const s = stylex.create({a: {width: [1, 2].map(triple)[1], height: fixed()}});
    `);
  },
  'apply-invalid-argument'(compile) {
    return out(compile, H + 'const twice = n => n * 2; export const s = stylex.create({a: {width: twice.apply(null, 3)}});');
  },
  'evaluated-function-properties'(compile) {
    return out(compile, H + `
      const f = x => x * 2;
      const g = f.bind(null);
      export const s = stylex.create({a: {
        width: f.__stylexParamCount,
        height: f.toString().length,
        content: [Object.hasOwn(f, 'length'), f.hasOwnProperty('name'), g.name, stylex.env.name(f)].join(),
      }});
    `, { env: { name: f => f.name } });
  },
  'simple-helpers-and-captured-constant'(compile) {
    return out(compile, H + `
      const unit = 4;
      const base = () => unit;
      const size = (n, offset) => n * base() + offset;
      export const s = stylex.create({a: {width: size(2, 1), height: size(3, 0)}});
    `);
  },
  'arrow-returning-style-object'(compile) {
    return out(compile, H + `
      const make = (color, width) => ({color, width});
      export const s = stylex.create({a: make('red', 2), b: make('blue', 3)});
    `);
  },
  'arrow-returning-callback'(compile) {
    return out(compile, H + `
      const scale = factor => n => n * factor;
      const twice = scale(2);
      const triple = scale(3);
      export const s = stylex.create({a: {width: [1, 2].map(twice)[1], height: triple(2)}});
    `);
  },
  'typed-arrow-helper'(compile) {
    return out(compile, H + `
      const twice = (n: number): number => n * 2;
      export const s = stylex.create({a: {width: twice(3)}});
    `, { filename: '/app/src/a.ts' });
  },
  'reference-identity-in-arrow'(compile) {
    return out(compile, H + `
      const x = {};
      const same = v => Object.is(v, v) && Object.is(x, x);
      export const s = stylex.create({a: {color: [{}].map(same)[0] ? 'red' : 'blue'}});
    `);
  },
  'arrow-with-unknown-input'(compile) {
    return out(compile, H + 'const twice = n => n * 2; export const s = stylex.create({a: {width: twice(runtime)}});');
  },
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
  // Not covered. Babel's functions still work after the transform. oxs's throw once it is done.
};
