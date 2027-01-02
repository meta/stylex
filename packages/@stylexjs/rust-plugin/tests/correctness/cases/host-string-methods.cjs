// `normalize()` and `localeCompare()` beyond the compiler's tables fold with Node's ICU data,
// through a host callback.

const H = "import * as stylex from '@stylexjs/stylex';\n";

function rules(compile, expr) {
  try {
    const r = compile(`${H}export const s = stylex.create({a: {content: String(${expr})}});\n`, { filename: '/app/src/a.js' });
    return r.metadata.stylex.map((x) => x[1].ltr);
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^.*?a\.js: /, '') };
  }
}

const exprs = {
  'nfkd-hangul': "'한'.normalize('NFKD').length",
  'bad-form-non-ascii': "'é'.normalize('X')",
  'locale-compare-options': "'a'.localeCompare('A', undefined, {sensitivity: 'base'})",
  'sort-locale-compare': "['b', 'ä', 'a', 'Z'].sort((x, y) => x.localeCompare(y)).join()",
};

const cases = {};
for (const [name, expr] of Object.entries(exprs)) cases[name] = (compile) => rules(compile, expr);
module.exports = cases;
