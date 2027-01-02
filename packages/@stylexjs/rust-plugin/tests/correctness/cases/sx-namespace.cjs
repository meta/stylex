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
  'occupied-namespace-and-uid': 'const stylex = 1, _stylex = 2; export const C = p => <div sx={p} />;',
  'uid-skips-free-reference': "import {create} from '@stylexjs/stylex'; export const C = p => <div sx={p} />; export const x = _stylex;",
  'shadowed-generated-import': 'export const A = p => <div sx={p}/>; export const B = ({stylex, q}) => <div sx={q}/>; export const C = p => <div sx={p}/>;',
  'shadowed-import-and-uid': "import * as stylex from '@stylexjs/stylex'; export const C = (stylex, _stylex, p) => <div sx={p}/>;",
  'first-namespace-in-source-order': "import * as z from '@stylexjs/stylex'; import * as a from '@stylexjs/stylex'; export const C = <div sx={p}/>;",
  'space-before-equals': "import { styles } from './styles'; export const view = <div sx ={styles.a} />;",
  'newline-before-equals': 'export const view = <div sx\n={styles.a} />;',
  'comment-before-equals': 'export const view = <div sx /* theme */ ={styles.a} />;',
  'line-comment-before-equals': 'export const view = <div sx // theme\n={styles.a} />;',
  'comma-expression': 'export const C = (a, b) => <div sx={a, b} />;',
  'comma-expression-with-comment': 'export const C = (a, b) => <div sx={log(a), a, b // last style\n} />;',
  'props-with-unknown-style': 'export const C = () => <><div sx={styles.root} /><b {...stylex.props(styles.a)} /></>;',
};

const cases = {};
cases['custom-name-before-equals'] = (compile) =>
  canonical(compile, 'export const view = <div css = {styles.a} />;', { sxPropName: 'css' });
for (const [name, code] of Object.entries(programs)) {
  cases[name] = (compile) => canonical(compile, code);
}
module.exports = cases;
