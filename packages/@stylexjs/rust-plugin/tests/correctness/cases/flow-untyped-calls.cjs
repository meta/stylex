// In a .js file without @flow, Babel's flow plugin reads `f<T>(x)` and `new C<T>(x)` as
// comparisons. With @flow, or under the typescript plugin, they are calls.

const path = require('node:path');

const ROOT = path.resolve(__dirname, '../../..');
const SM = process.env.STYLEX_MAIN || path.resolve(ROOT, '../../..');
const babel = require(require.resolve('@babel/core', { paths: [SM] }));
const real = require(path.join(SM, 'packages/@stylexjs/babel-plugin/lib/index.js'));
const flowStrip = require.resolve('@babel/plugin-transform-flow-strip-types', { paths: [SM] });
// Edits the program before StyleX sees it.
const prepend = ({ types: t }) => ({ visitor: { Program: (path) => void path.unshiftContainer('body', t.expressionStatement(t.stringLiteral('x'))) } });
const oxsBabel = require(path.join(path.dirname(require.resolve(process.env.OXS || path.join(ROOT, 'js/index.js'))), 'babel.js'));

const H = "import * as stylex from '@stylexjs/stylex';\nconst a = 1, b = 2, c = 3, T = 4;\n";
const TYPED = 'function f(x: number): number { return x; }\n';
const Z = "const s = stylex.create({x: {zIndex: z ? 1 : 2}});\nexport const p = stylex.props(s.x);\n";

// Whether props() folded.
const result = (r) => ({ folded: /className/.test(r.code), stylex: r.metadata.stylex });
const thrown = (e) => ({ threw: String(e && e.message).split('\n')[0].replace(/^[^:]*\.js: /, '') });

const programs = {
  comparison: H + TYPED + 'const z = a<b>(c);\n' + Z,
  'props-not-called': H + TYPED + "const s = stylex.create({x: {zIndex: 1}});\nexport const p = stylex.props<T>(s.x);\n",
  // A Flow cast sends the file to Flow's parser.
  'comparison-flow-parser': H + 'const q = (a: any);\nconst z = a<b>(c);\n' + Z,
  'props-not-called-flow-parser': H + "const q = (a: any);\nconst s = stylex.create({x: {zIndex: 1}});\nexport const p = stylex.props<T>(s.x);\n",
  'pragma-call': '// @flow\n' + H + TYPED + "const s = stylex.create({x: {zIndex: 1}});\nexport const p = stylex.props<T>(s.x);\n",
};

const cases = {};
for (const [name, code] of Object.entries(programs)) {
  cases[name] = (compile) => {
    try {
      return result(compile(code));
    } catch (e) {
      return thrown(e);
    }
  };
}
// Babel's typescript parser plugin on a .js file reads a call.
cases['typescript-plugin-call'] = (_compile, { which }) => {
  const plugin = which === 'babel' ? real.default ?? real : oxsBabel;
  const code = H + TYPED + "const s = stylex.create({x: {zIndex: 1}});\nexport const p = stylex.props<T>(s.x);\n";
  try {
    return result(babel.transformSync(code, { filename: '/app/src/a.js', babelrc: false, configFile: false, parserOpts: { plugins: ['typescript', 'jsx'] }, plugins: [[plugin, {}]] }));
  } catch (e) {
    return thrown(e);
  }
};
// flow-strip-types drops the @flow comment first. The file is still read as it was with it.
cases['pragma-call-after-flow-strip'] = (_compile, { which }) => {
  const plugin = which === 'babel' ? real.default ?? real : oxsBabel;
  const code = '// @flow\n' + H + TYPED + "const s = stylex.create({x: {zIndex: 1}});\nexport const p = stylex.props<T>(s.x);\n";
  try {
    return result(babel.transformSync(code, { filename: '/app/src/a.js', babelrc: false, configFile: false, parserOpts: { plugins: ['flow', 'jsx'] }, plugins: [flowStrip, prepend, [plugin, {}]] }));
  } catch (e) {
    return thrown(e);
  }
};
module.exports = cases;
