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
  'props-with-unknown-style': 'export const C = () => <><div sx={styles.root} /><b {...stylex.props(styles.a)} /></>;',
};

const cases = {};
for (const [name, code] of Object.entries(programs)) {
  cases[name] = (compile) => canonical(compile, code);
}
cases['space-before-equals-without-an-import'] = (compile) =>
  canonical(compile, 'export const C = () => <div sx ={styles.root} />;');
cases['comment-before-equals-on-a-custom-prop'] = (compile) =>
  canonical(compile, 'export const C = () => <div cssProp /* ok */ ={styles.root} />;', { sxPropName: 'cssProp' });
module.exports = cases;
