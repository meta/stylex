// Comments in Babel-printed output. Only Babel prints comments, so the transformSync form runs
// through the package's Babel plugin here too.

const path = require('node:path');

const ROOT = path.resolve(__dirname, '../../..');
const SM = process.env.STYLEX_MAIN || path.resolve(ROOT, '../../..');
const babel = require(require.resolve('@babel/core', { paths: [SM] }));
const oxsBabel = require(path.join(path.dirname(require.resolve(process.env.OXS || path.join(ROOT, 'js/index.js'))), 'babel.js'));

const H = "import * as stylex from '@stylexjs/stylex';\n";

function printed(compile, which, code, opts = {}) {
  try {
    if (which !== 'oxs') return compile(H + code, opts).code;
    return babel.transformSync(H + code, {
      filename: '/app/src/a.js',
      babelrc: false,
      configFile: false,
      parserOpts: { plugins: ['jsx', 'flow'] },
      plugins: [[oxsBabel, opts]],
    }).code;
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

const programs = {
  'bare-return-then-call': "const styles = stylex.create({a: {color: 'red'}});\nexport function f() { return // c\n/* b */ stylex.props(styles.a); }",
  // Comments between the parentheses of a props() call with no arguments stay in the object.
  'empty-props-two-blocks': 'export const C = () => <span {...stylex.props(/* a */ /* b */)} />;',
};

const cases = {};
for (const [name, code] of Object.entries(programs)) {
  cases[name] = (compile, { which }) => printed(compile, which, code, { runtimeInjection: true });
}
module.exports = cases;
