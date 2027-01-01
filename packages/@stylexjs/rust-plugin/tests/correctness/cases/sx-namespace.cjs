// The namespace import an `sx` prop adds joins the StyleX imports, so Babel also compiles the
// file's other `stylex.props()` and `stylex.attrs()` calls.

const path = require('node:path');

const SM = process.env.STYLEX_MAIN || path.resolve(__dirname, '../../../../../..');
const parser = require(require.resolve('@babel/parser', { paths: [SM] }));
const generate = require(require.resolve('@babel/generator', { paths: [SM] })).default;

function canonical(compile, code, opts = {}) {
  try {
    const r = compile(code, { sxPropName: 'sx', ...opts });
    const ast = parser.parse(r.code, { sourceType: 'module', plugins: ['jsx', 'flow'] });
    return generate(ast, { comments: false, compact: true }).code;
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

const programs = {
  'space-before-equals': "import { styles } from './styles'; export const view = <div sx ={styles.a} />;",
  'newline-before-equals': 'export const view = <div sx\n={styles.a} />;',
  'comment-before-equals': 'export const view = <div sx /* theme */ ={styles.a} />;',
  'line-comment-before-equals': 'export const view = <div sx // theme\n={styles.a} />;',
  'props-with-unknown-style': 'export const C = () => <><div sx={styles.root} /><b {...stylex.props(styles.a)} /></>;',
};

const cases = {};
cases['custom-name-before-equals'] = (compile) =>
  canonical(compile, 'export const view = <div css = {styles.a} />;', { sxPropName: 'css' });
for (const [name, code] of Object.entries(programs)) {
  cases[name] = (compile) => canonical(compile, code);
}
module.exports = cases;
