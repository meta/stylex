// Where the imports StyleX adds land next to helpers other plugins in the same Babel pass add
// (rest spread's `_objectWithoutProperties`, the classic JSX transform's `_extends`). Babel's
// StyleX unshifts the sx import at the first sx prop and the injection import (marked for
// block hoisting) when it compiles the first style. Only Babel runs plugins, so the
// transformSync form runs through the package's Babel plugin here too.

const path = require('node:path');

const ROOT = path.resolve(__dirname, '../../..');
const SM = process.env.STYLEX_MAIN || path.resolve(ROOT, '../../..');
const babel = require(require.resolve('@babel/core', { paths: [SM] }));
const real = require(path.join(SM, 'packages/@stylexjs/babel-plugin/lib/index.js'));
const { stylexFirst: firstPass } = require('../first.cjs');
const oxsBabel = require(path.join(path.dirname(require.resolve(process.env.OXS || path.join(ROOT, 'js/index.js'))), 'babel.js'));
const rest = require.resolve('@babel/plugin-transform-object-rest-spread', { paths: [SM] });
const jsx = require.resolve('@babel/plugin-transform-react-jsx', { paths: [SM] });

function run(which, code, options, others, stylexAt = 0) {
  const plugin = which !== 'oxs' && which !== 'oxs-babel' ? real.default ?? real : oxsBabel;
  try {
    return (which.startsWith('babel-') ? firstPass(babel, real, which === 'babel-alone') : babel).transformSync(code, {
      filename: '/app/src/a.js',
      babelrc: false,
      configFile: false,
      parserOpts: { plugins: ['jsx', 'flow'] },
      plugins: [...others.slice(0, stylexAt), [plugin, options], ...others.slice(stylexAt)],
    }).code;
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

const programs = {
  'sx-with-classic-jsx': ['export const C = (p) => <div {...p} sx={styles.a} />;', { sxPropName: 'sx' }, [[jsx, { runtime: 'classic' }]]],
};

// A conditional sx value folds to an indexed object; StyleX after the classic JSX transform,
// with a component's own props() spread before the sx element.
programs['sx-conditional-automatic-jsx-rest'] = [
  "const styles = stylex.create({a: {color: 'red'}, b: {color: 'blue'}});\nexport function C({x}) { return <><div sx={x ? styles.a : styles.b} /></>; }".replace(/^/, "import {create} from '@stylexjs/stylex';\n").replace('stylex.create', 'create'),
  { sxPropName: 'sx' },
  [[jsx, { runtime: 'automatic' }], rest],
];
programs['sx-after-classic-jsx-with-component-spread'] = [
  "import { props } from '@stylexjs/stylex';\nexport function C() { return <><Foo.Bar {...props()} key=\"k\" /><div sx={[]} /></>; }",
  { sxPropName: 'sx' },
  [[jsx, { runtime: 'classic' }]],
  1,
];
const cases = {};
for (const [name, [code, options, others, at]] of Object.entries(programs)) {
  cases[name] = (_compile, { which }) => run(which, code, options, others, at);
}
module.exports = cases;
// js/babel.js matches the Babel plugin run first, in a pass of its own (tests/correctness/first.cjs).
Object.defineProperty(module.exports, 'stylexFirst', { value: true });
