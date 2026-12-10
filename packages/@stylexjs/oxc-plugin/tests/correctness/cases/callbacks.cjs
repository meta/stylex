// Values thrown by the caller's callbacks reach the caller as thrown, with @babel/core's
// `filename: ` prefix and code, like Babel.

const H = "import * as stylex from '@stylexjs/stylex';\n";
const ENV = H + "export const s = stylex.create({a: {color: stylex.env.f('x')}});\n";

function describe(e, boom) {
  return {
    same: boom !== undefined && e === boom,
    type: e === null ? 'null' : typeof e === 'object' ? e.constructor.name : typeof e,
    message: e != null ? e.message : undefined,
    code: e != null ? e.code : undefined,
  };
}

// Runs `fn` and describes what it threw, or the CSS it produced.
function outcome(fn, boom) {
  try {
    const r = fn();
    return { css: r.metadata.stylex.map((x) => x[1].ltr) };
  } catch (e) {
    return { threw: describe(e, boom) };
  }
}

const throwing = (value) => () => {
  throw value;
};

const resolution = (overrides) => ({
  type: 'custom',
  filePathResolver: (p) => (p.startsWith('.') ? `/app/src/${p.replace(/^\.\//, '')}.js` : null),
  getCanonicalFilePath: (p) => p,
  ...overrides,
});

module.exports = {
  'env-throws-error'(compile) {
    const boom = new Error('boom-env');
    return outcome(() => compile(ENV, { env: { f: throwing(boom) } }), boom);
  },
  'env-throws-error-with-code'(compile) {
    const boom = Object.assign(new Error('boom-env'), { code: 'E_MINE' });
    return outcome(() => compile(ENV, { env: { f: throwing(boom) } }), boom);
  },
  'env-throws-type-error'(compile) {
    const boom = new TypeError('boom-type');
    return outcome(() => compile(ENV, { env: { f: throwing(boom) } }), boom);
  },
  'env-throws-string'(compile) {
    return outcome(() => compile(ENV, { env: { f: throwing('plain-string') } }));
  },
  'env-throws-null'(compile) {
    return outcome(() => compile(ENV, { env: { f: throwing(null) } }));
  },
  'env-throws-undefined'(compile) {
    return outcome(() => compile(ENV, { env: { f: throwing(undefined) } }));
  },
  'env-throws-number'(compile) {
    return outcome(() => compile(ENV, { env: { f: throwing(42) } }));
  },
  'env-throws-plain-object'(compile) {
    const boom = { reason: 'x' };
    return outcome(() => compile(ENV, { env: { f: throwing(boom) } }), boom);
  },
  'env-throws-frozen-error'(compile) {
    const boom = Object.freeze(new Error('frozen'));
    return outcome(() => compile(ENV, { env: { f: throwing(boom) } }), boom);
  },
  'env-stack-overflow'(compile) {
    const rec = (n) => rec(n + 1) + 1;
    return outcome(() => compile(ENV, { env: { f: () => rec(0) } }));
  },
  'env-method-throws'(compile) {
    const boom = new Error('boom-method');
    const code = H + "export const s = stylex.create({a: {color: stylex.env.o.m('x')}});\n";
    return outcome(() => compile(code, { env: { o: { m: throwing(boom) } } }), boom);
  },
  'env-later-callbacks-not-called'(compile) {
    const boom = new Error('first');
    let calls = 0;
    const code = H + "export const s = stylex.create({a: {color: stylex.env.f('x'), width: stylex.env.g(1)}});\n";
    const r = outcome(() => compile(code, { env: { f: throwing(boom), g: () => ((calls += 1), '1px') } }), boom);
    return { ...r, calls };
  },
  'env-relative-filename'(compile) {
    const boom = new Error('boom-env');
    return outcome(() => compile(ENV, { filename: 'src/rel.js', env: { f: throwing(boom) } }), boom);
  },
  'resolver-throws'(compile) {
    const boom = new Error('boom-resolver');
    const code = H + "import {c} from './tokens.stylex';\nexport const s = stylex.create({a: {color: c.x}});\n";
    return outcome(() => compile(code, { unstable_moduleResolution: resolution({ filePathResolver: throwing(boom) }) }), boom);
  },
  'resolver-throws-string'(compile) {
    const code = H + "import {c} from './tokens.stylex';\nexport const s = stylex.create({a: {color: c.x}});\n";
    return outcome(() => compile(code, { unstable_moduleResolution: resolution({ filePathResolver: throwing('nope') }) }));
  },
  'canonical-path-throws'(compile) {
    const boom = new Error('boom-canonical');
    const code = H + "export const c = stylex.defineVars({x: 'red'});\n";
    return outcome(
      () => compile(code, { filename: '/app/src/tokens.stylex.js', unstable_moduleResolution: resolution({ getCanonicalFilePath: throwing(boom) }) }),
      boom,
    );
  },
  'canonical-path-throws-on-import'(compile) {
    const boom = new Error('boom-canonical');
    const code = H + "import {c} from './tokens.stylex';\nexport const s = stylex.create({a: {color: c.x}});\n";
    return outcome(() => compile(code, { unstable_moduleResolution: resolution({ getCanonicalFilePath: throwing(boom) }) }), boom);
  },
  'debug-file-path-throws'(compile) {
    const boom = new Error('boom-debug');
    const code = H + "export const s = stylex.create({a: {color: 'red'}});\n";
    return outcome(() => compile(code, { debug: true, debugFilePath: throwing(boom) }), boom);
  },
  'debug-file-path-throws-string'(compile) {
    const code = H + "export const s = stylex.create({a: {color: 'red'}});\n";
    return outcome(() => compile(code, { debug: true, debugFilePath: throwing('nope') }));
  },
  'env-ok-after-throw'(compile) {
    // The compiler is cached by options. A throw must not leak into the next file.
    const opts = { env: { f: throwing(new Error('once')) } };
    outcome(() => compile(ENV, opts));
    opts.env.f = () => 'red';
    return outcome(() => compile(ENV, opts));
  },
};
