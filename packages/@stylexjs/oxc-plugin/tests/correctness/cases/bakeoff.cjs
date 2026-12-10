// Behaviors a comparison of the native ports found only #2008 had, that are real Babel behaviors:
// empty `[]` fallbacks, the `<length-percentage>` syntax name, `defaultMarker()`, and the
// legacy `stylex()` call.

const H = "import * as stylex from '@stylexjs/stylex';\n";
const D = "import stylex from '@stylexjs/stylex';\n";

function out(compile, code, opts = {}) {
  try {
    const r = compile(code, opts);
    // Code layout differs between printers. Keep the strings and class names it holds.
    const strings = (r.code.match(/"[^"\n]*"|'[^'\n]*'/g) || []).map((s) => s.slice(1, -1)).filter((s) => !s.includes('@stylexjs'));
    return { rules: r.metadata.stylex.map((x) => [x[0], x[1].ltr, x[2]]), strings };
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

const vars = { filename: '/app/src/tokens.stylex.js', unstable_moduleResolution: { type: 'commonJS', rootDir: '/app' } };

module.exports = {
  // ---- empty [] fallbacks
  'empty-array-value'(compile) {
    return out(compile, H + "export const s = stylex.create({a: {color: [], width: 1}});\n");
  },
  'empty-array-in-conditions'(compile) {
    return out(compile, H + "export const s = stylex.create({a: {color: {default: [], ':hover': 'red'}}});\n");
  },
  'nested-empty-arrays'(compile) {
    return out(compile, H + "export const s = stylex.create({a: {color: [[], 'red']}});\n");
  },
  'array-of-one'(compile) {
    return out(compile, H + "export const s = stylex.create({a: {color: ['red']}});\n");
  },
  'first-that-works-empty'(compile) {
    return out(compile, H + "export const s = stylex.create({a: {color: stylex.firstThatWorks()}});\n");
  },
  'first-that-works-with-empty'(compile) {
    return out(compile, H + "export const s = stylex.create({a: {position: stylex.firstThatWorks([], 'sticky', 'fixed')}});\n");
  },
  'empty-array-define-vars'(compile) {
    return out(compile, H + "export const v = stylex.defineVars({c: [], d: {default: [], '@media (min-width: 1px)': 'red'}});\n", vars);
  },
  'empty-array-keyframes'(compile) {
    return out(compile, H + "const k = stylex.keyframes({from: {color: []}, to: {color: 'red'}});\nexport const s = stylex.create({a: {animationName: k}});\n");
  },
  'empty-array-create-theme'(compile) {
    return out(
      compile,
      H + "export const v = stylex.defineVars({c: 'red'});\nexport const t = stylex.createTheme(v, {c: []});\n",
      vars,
    );
  },
  // ---- <length-percentage>
  'length-percentage-type'(compile) {
    return out(compile, H + "export const v = stylex.defineVars({w: stylex.types.lengthPercentage('10px')});\n", vars);
  },
  'length-percentage-conditional'(compile) {
    return out(
      compile,
      H + "export const v = stylex.defineVars({w: stylex.types.lengthPercentage({default: '10px', '@media (min-width: 600px)': '50%'})});\n",
      vars,
    );
  },
  'length-percentage-theme'(compile) {
    return out(
      compile,
      H + "export const v = stylex.defineVars({w: stylex.types.lengthPercentage('10px')});\nexport const t = stylex.createTheme(v, {w: stylex.types.lengthPercentage('20%')});\n",
      vars,
    );
  },
  'other-types'(compile) {
    return out(
      compile,
      H +
        "export const v = stylex.defineVars({a: stylex.types.length('1px'), b: stylex.types.percentage('5%'), c: stylex.types.color('red'), d: stylex.types.angle('1deg'), e: stylex.types.integer(1), f: stylex.types.number(1.5), g: stylex.types.time('1s'), h: stylex.types.resolution('1dpi'), i: stylex.types.image('url(a.png)'), j: stylex.types.transformFunction('scale(1)'), k: stylex.types.transformList('scale(1)'), l: stylex.types.url('url(a.png)')});\n",
      vars,
    );
  },
  // ---- defaultMarker
  'default-marker'(compile) {
    return out(compile, H + "export const m = stylex.defaultMarker();\n");
  },
  'default-marker-named-import'(compile) {
    return out(compile, "import {defaultMarker} from '@stylexjs/stylex';\nexport const m = defaultMarker();\n");
  },
  'default-marker-in-props'(compile) {
    return out(compile, H + "const s = stylex.create({a: {color: 'red'}});\nexport const p = stylex.props(s.a, stylex.defaultMarker());\n");
  },
  'default-marker-spread'(compile) {
    return out(compile, H + "export const p = {...stylex.defaultMarker()};\n");
  },
  'default-marker-prefix'(compile) {
    return out(compile, H + "export const m = stylex.defaultMarker();\n", { classNamePrefix: 'app' });
  },
  'default-marker-with-when'(compile) {
    return out(
      compile,
      H + "export const s = stylex.create({a: {color: {default: 'red', [stylex.when.ancestor(':hover')]: 'blue', [stylex.when.descendant(':focus')]: 'green'}}});\nexport const m = stylex.defaultMarker();\n",
    );
  },
  'default-marker-arguments'(compile) {
    return out(compile, H + "export const m = stylex.defaultMarker(1);\n");
  },
  'default-marker-arguments-in-props'(compile) {
    return out(compile, H + "const s = stylex.create({a: {color: 'red'}});\nexport const p = stylex.props(s.a, stylex.defaultMarker('x'));\n");
  },
  'default-marker-arguments-in-create'(compile) {
    return out(compile, H + "export const s = stylex.create({a: {color: {default: 'red', [stylex.when.ancestor(':hover', stylex.defaultMarker(1))]: 'blue'}}});\n");
  },
  // ---- legacy stylex()
  'legacy-call'(compile) {
    return out(compile, D + "const s = stylex.create({a: {color: 'red'}, b: {width: 1}});\nexport const c = stylex(s.a, s.b);\n");
  },
  'legacy-call-conditional'(compile) {
    return out(compile, D + "const s = stylex.create({a: {color: 'red'}, b: {color: 'blue'}});\nexport const c = (x) => stylex(s.a, x && s.b);\n");
  },
  'legacy-call-array'(compile) {
    return out(compile, D + "const s = stylex.create({a: {color: 'red'}, b: {width: 1}});\nexport const c = stylex([s.a, [s.b]]);\n");
  },
  'legacy-call-falsy'(compile) {
    return out(compile, D + "const s = stylex.create({a: {color: 'red'}});\nexport const c = stylex(null, false, undefined, s.a);\n");
  },
  'legacy-call-empty'(compile) {
    return out(compile, D + "export const c = stylex();\n");
  },
  'legacy-call-namespace-import'(compile) {
    return out(compile, H + "const s = stylex.create({a: {color: 'red'}});\nexport const c = stylex(s.a);\n");
  },
  'legacy-call-override'(compile) {
    return out(compile, D + "const s = stylex.create({a: {color: 'red', width: 1}, b: {color: 'blue'}});\nexport const c = stylex(s.a, s.b);\n");
  },
  'legacy-call-dev'(compile) {
    return out(compile, D + "const s = stylex.create({a: {color: 'red'}});\nexport const c = stylex(s.a);\n", { dev: true });
  },
  'legacy-call-dynamic'(compile) {
    return out(compile, D + "const s = stylex.create({a: (w) => ({width: w})});\nexport const c = (w) => stylex(s.a(w));\n");
  },
};
