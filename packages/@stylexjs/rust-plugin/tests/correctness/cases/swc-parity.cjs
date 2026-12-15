// Real Babel behaviors that the previous version had and this compiler once missed:
// empty `[]` fallbacks, the `<length-percentage>` syntax name, `defaultMarker()`, and the
// legacy `stylex()` call.

const H = "import * as stylex from '@stylexjs/stylex';\n";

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
  'empty-array-define-vars'(compile) {
    return out(compile, H + "export const v = stylex.defineVars({c: [], d: {default: [], '@media (min-width: 1px)': 'red'}});\n", vars);
  },
  'empty-array-create-theme'(compile) {
    return out(
      compile,
      H + "export const v = stylex.defineVars({c: 'red'});\nexport const t = stylex.createTheme(v, {c: []});\n",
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
  'default-marker-arguments'(compile) {
    return out(compile, H + "export const m = stylex.defaultMarker(1);\n");
  },
  'default-marker-arguments-in-props'(compile) {
    return out(compile, H + "const s = stylex.create({a: {color: 'red'}});\nexport const p = stylex.props(s.a, stylex.defaultMarker('x'));\n");
  },
  'default-marker-arguments-in-create'(compile) {
    return out(compile, H + "export const s = stylex.create({a: {color: {default: 'red', [stylex.when.ancestor(':hover', stylex.defaultMarker(1))]: 'blue'}}});\n");
  },
};
