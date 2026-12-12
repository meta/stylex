// A type-stripping plugin in the same Babel pass (preset-typescript, flow-strip-types, as in
// Next.js and babel-loader builds) removes `as`, `satisfies`, `!` and Flow casts as the
// traversal enters them. Babel's StyleX folds props() at Program exit, after they are gone, and
// compiles create() calls as it enters them (their arguments keep the wrappers). Only Babel
// runs plugins, so the transformSync form runs through the package's Babel plugin here too.

const path = require('node:path');

const ROOT = path.resolve(__dirname, '../../..');
const SM = process.env.STYLEX_MAIN || path.resolve(ROOT, '../../..');
const babel = require(require.resolve('@babel/core', { paths: [SM] }));
const real = require(path.join(SM, 'packages/@stylexjs/babel-plugin/lib/index.js'));
const { stylexFirst: firstPass } = require('../first.cjs');
const oxsBabel = require(path.join(path.dirname(require.resolve(process.env.OXS || path.join(ROOT, 'js/index.js'))), 'babel.js'));
const ts = require.resolve('@babel/plugin-transform-typescript', { paths: [SM] });
const flow = require.resolve('@babel/plugin-transform-flow-strip-types', { paths: [SM] });

const H = "import * as stylex from '@stylexjs/stylex';\nconst styles = stylex.create({a: {color: 'red'}, b: {color: 'blue'}});\n";

function run(which, code, kind, stylexFirst = true, options = {}) {
  const plugin = which !== 'oxs' && which !== 'oxs-babel' ? real.default ?? real : oxsBabel;
  const strip = kind === 'ts' ? [ts, { isTSX: false }] : kind === 'tsonly' ? [ts, { isTSX: true, onlyRemoveTypeImports: true }] : [flow];
  if (kind === 'tsonly') kind = 'ts';
  const plugins = stylexFirst ? [[plugin, options], strip] : [strip, [plugin, options]];
  try {
    const r = (which.startsWith('babel-') ? firstPass(babel, real, which === 'babel-alone') : babel).transformSync(code.startsWith('import ') ? code : H + code, {
      filename: kind === 'ts' ? '/app/src/a.ts' : '/app/src/a.js',
      babelrc: false,
      configFile: false,
      parserOpts: { plugins: kind === 'ts' ? ['typescript', 'jsx'] : ['flow', 'jsx'] },
      plugins: plugins.map((pl) => (pl[0] === ts ? [ts, { ...pl[1], isTSX: true }] : pl)),
    });
    return r.code;
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.[jt]s: /, '') };
  }
}

const programs = {
  'ts-value-inside-create': ['ts', "export const t = stylex.create({c: {color: 'green' as const}});"],
  'flow-cast': ['flow', 'export const x = stylex.props((styles.a: any));'],
  // A doc comment between a removed create() and an interface: Babel removes the create() at
  // Program exit, after TypeScript removed the interface, so the comment goes to the next statement.
  'ts-doc-comment-on-interface-after-removed-create': ['ts', "import * as stylex from '@stylexjs/stylex';\nconst n = 1;\n\nconst styles = stylex.create({a: {color: 'red'}});\n\n/**\n * doc\n */\ninterface S {\n  a: boolean;\n}\n\nexport const x = stylex.props(styles.a);"],
  'flow-cast-array': ['flow', 'export const x = stylex.props([(styles.a: any), styles.b]);'],
};

const cases = {};
for (const [name, [kind, code, first, options]] of Object.entries(programs)) {
  cases[name] = (_compile, { which }) => run(which, code, kind, first !== false, options);
}
module.exports = cases;
// js/babel.js matches the Babel plugin run first, in a pass of its own (tests/correctness/first.cjs).
Object.defineProperty(module.exports, 'stylexFirst', { value: true });
