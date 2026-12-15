// A file Babel parses as a script (sourceType 'unambiguous' without import/export) requires the
// runtime injection module, as @babel/helper-module-imports does there, and calls that variable.
// Only Babel decides the sourceType, so the transformSync form runs through the package's Babel
// plugin too.

const path = require('node:path');

const ROOT = path.resolve(__dirname, '../../..');
const SM = process.env.STYLEX_MAIN || path.resolve(ROOT, '../../..');
const babel = require(require.resolve('@babel/core', { paths: [SM] }));
const real = require(path.join(SM, 'packages/@stylexjs/babel-plugin/lib/index.js'));
const oxsBabel = require(path.join(path.dirname(require.resolve(process.env.OXS || path.join(ROOT, 'js/index.js'))), 'babel.js'));

const code = "const stylex = require('@stylexjs/stylex');\nconst styles = stylex.create({a: {color: 'red'}, b: {color: 'blue'}});\nmodule.exports = styles;\n";

function run(which, runtimeInjection, src = code) {
  const plugin = which === 'babel' ? real.default ?? real : oxsBabel;
  try {
    return babel.transformSync(src, { filename: '/app/src/a.js', babelrc: false, configFile: false, sourceType: 'unambiguous', plugins: [[plugin, { runtimeInjection }]] }).code;
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

module.exports = {
  'named-source': (_c, { which }) => run(which, { from: './inject', as: 'inject' }),
  'name-taken': (_c, { which }) => run(which, true, 'const _inject = 1;\n' + code),
};
