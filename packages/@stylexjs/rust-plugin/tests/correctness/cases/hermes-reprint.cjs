// A file parsed by hermes-parser's syntax plugin (component syntax), or edited by an earlier
// plugin, is reprinted for the compiler. JSX text keeps its own indentation in the output, and
// children an earlier plugin left without whitespace between them stay that way. Only Babel
// runs plugins, so the transformSync form runs through the package's Babel plugin here too.

const path = require('node:path');

const ROOT = path.resolve(__dirname, '../../..');
const SM = process.env.STYLEX_MAIN || path.resolve(ROOT, '../../..');
const babel = require(require.resolve('@babel/core', { paths: [SM] }));
const real = require(path.join(SM, 'packages/@stylexjs/babel-plugin/lib/index.js'));
const { stylexFirst: firstPass } = require('../first.cjs');
const oxsBabel = require(path.join(path.dirname(require.resolve(process.env.OXS || path.join(ROOT, 'js/index.js'))), 'babel.js'));
const hermes = require.resolve('babel-plugin-syntax-hermes-parser', { paths: [SM] });

function run(which, code, before = [hermes], options = {}) {
  const plugin = which !== 'oxs' && which !== 'oxs-babel' ? real.default ?? real : oxsBabel;
  try {
    return (which.startsWith('babel-') ? firstPass(babel, real, which === 'babel-alone') : babel).transformSync(code, {
      filename: '/app/src/a.js',
      babelrc: false,
      configFile: false,
      ...(before.includes(hermes) ? {} : { parserOpts: { plugins: ['jsx', 'flow'] } }),
      plugins: [...before, [plugin, options]],
    }).code;
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

const programs = {
};

const cases = {};
for (const [name, code] of Object.entries(programs)) cases[name] = (_compile, { which }) => run(which, code);
// Comment edits an earlier plugin made (flow-strip-types drops the @flow pragma) and comments
// hermes-parser leaves unattached (the docblock) carry over to the compiled program.
const flowStrip = require.resolve('@babel/plugin-transform-flow-strip-types', { paths: [SM] });
// A reprint (the annotation makes the program differ from a parse of the file once
// flow-strip-types ran) keeps the pragma comment flow-strip-types emptied and marked ignored.
{
  const jsx = require.resolve('@babel/plugin-transform-react-jsx', { paths: [SM] });
  const jsxDev = require.resolve('@babel/plugin-transform-react-jsx-development', { paths: [SM] });
  const code = "// @flow\nimport * as stylex from '@stylexjs/stylex';\nexport const styles: $FlowFixMe = stylex.create({title: {opacity: (0: number)}});\nexport function C() {\n  return <Button />;\n}\n";
}
const S = "import * as stylex from '@stylexjs/stylex';\nconst s = stylex.create({b: {color: 'red'}});\n";
// hermes-parser reads a getter in a declared class as a property with a function type, which
// Babel's printer prints as `get x: () => number`, a syntax error: the file's own text compiles.
for (const [name, decl] of [
]) {
  cases[name] = (_compile, { which }) => {
    const plugin = which !== 'oxs' && which !== 'oxs-babel' ? real.default ?? real : oxsBabel;
    const code = `${S}${decl}\nexport const p = stylex.props(s.b);\n`;
    try {
      return (which.startsWith('babel-') ? firstPass(babel, real, which === 'babel-alone') : babel).transformSync(code, { filename: '/app/src/a.js', babelrc: false, configFile: false, plugins: [hermes, [plugin, {}], flowStrip] }).code;
    } catch (e) {
      return { threw: String(e && e.message).split('\n')[0] };
    }
  };
}
// hermes-parser applies no strict-mode checks, so the file compiles in Babel.
for (const [name, line] of [
  ['hermes-with', 'with (o) {}'],
]) {
  cases[name] = (_compile, { which }) => run(which, `${S}${line}\nexport const p = stylex.props(s.b);\n`, [hermes, flowStrip]);
}
module.exports = cases;
// js/babel.js matches the Babel plugin run first, in a pass of its own (tests/correctness/first.cjs).
Object.defineProperty(module.exports, 'stylexFirst', { value: true });
