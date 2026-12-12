// Values thrown by the caller's callbacks reach the caller as thrown, with @babel/core's
// `filename: ` prefix and code, like Babel.

const H = "import * as stylex from '@stylexjs/stylex';\n";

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
  'resolver-throws-string'(compile) {
    const code = H + "import {c} from './tokens.stylex';\nexport const s = stylex.create({a: {color: c.x}});\n";
    return outcome(() => compile(code, { unstable_moduleResolution: resolution({ filePathResolver: throwing('nope') }) }));
  },
  'canonical-path-throws-on-import'(compile) {
    const boom = new Error('boom-canonical');
    const code = H + "import {c} from './tokens.stylex';\nexport const s = stylex.create({a: {color: c.x}});\n";
    return outcome(() => compile(code, { unstable_moduleResolution: resolution({ getCanonicalFilePath: throwing(boom) }) }), boom);
  },
  'debug-file-path-throws-string'(compile) {
    const code = H + "export const s = stylex.create({a: {color: 'red'}});\n";
    return outcome(() => compile(code, { debug: true, debugFilePath: throwing('nope') }));
  },
};
