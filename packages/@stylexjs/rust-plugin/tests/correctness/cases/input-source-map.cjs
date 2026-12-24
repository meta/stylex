// Debug data uses the input source map, also for files that are reprinted for the compiler.

const path = require('node:path');

const ROOT = path.resolve(__dirname, '../../..');
const SM = process.env.STYLEX_MAIN || path.resolve(ROOT, '../../..');
const req = (m) => require(require.resolve(m, { paths: [SM] }));
const babel = req('@babel/core');
const { encode } = req('@jridgewell/sourcemap-codec');
const real = require(path.join(SM, 'packages/@stylexjs/babel-plugin/lib/index.js'));
const oxs = require(process.env.OXS || path.join(ROOT, 'js/index.js'));
const oxsBabel = require(path.join(path.dirname(require.resolve(process.env.OXS || path.join(ROOT, 'js/index.js'))), 'babel.js'));
const hermes = req('babel-plugin-syntax-hermes-parser');

const code = `import * as stylex from '@stylexjs/stylex';
export const s = stylex.create({ a: { color: 'red' }, 'b-c': { color: 'blue' },
  4: { color: 'green' },
});
`;
// Each key maps to another source and line. The last one has two mappings.
const lines = [[], [[33, 0, 4, 0], [54, 1, 9, 0]], [[2, 2, 14, 0], [2, 3, 19, 0]]];
const map = {
  version: 3,
  names: [],
  sources: ['../lib/a.js', 'file:///x/b%20c.js', '/y/d.js', null],
  mappings: encode(lines),
};

function tags(which, { source = code, inputSourceMap = map, options, before = [] } = {}) {
  const filename = '/app/src/a.js';
  const debug = { debug: true, enableDebugDataProp: true, ...options };
  const out =
    which === 'oxs' && before.length === 0
      ? oxs.transformSync(source, { ...debug, filename, inputSourceMap })
      : babel.transformSync(source, {
          filename,
          babelrc: false,
          configFile: false,
          inputSourceMap,
          sourceMaps: false,
          plugins: [...before, [which === 'babel' ? real.default ?? real : oxsBabel, debug]],
        });
  return [...out.code.matchAll(/\$\$css: ("[^"]*"|true)/g)].map((m) => m[1]);
}

// An earlier plugin in the same pass edits the file, so the compiler sees a print of its AST.
const rename = ({ types: t }) => ({
  visitor: {
    Program(p) {
      p.unshiftContainer('body', t.expressionStatement(t.callExpression(t.identifier('setup'), [])));
    },
  },
});
const component = `// @flow
${code}export component C(x: number, y?: string = 'q') { return x; }
`;
const at = (line, column, m) => ({ offset: { line, column }, map: m });
const one = (source, extra) => ({ version: 3, names: [], sources: [source], mappings: 'AAAA;AACA;AACA;AACA', ...extra });

const variants = {
  plain: {},
  'debug-file-path': { options: { debugFilePath: (p) => `<${p}>` } },
  'edited-by-a-plugin': { before: [rename] },
  hermes: { before: [hermes] },
  'flow-component': { source: component, before: [hermes], inputSourceMap: { ...map, mappings: encode([[], ...lines]) } },
  sections: {
    inputSourceMap: { version: 3, sections: [at(0, 0, one('one.js')), at(1, 50, one('two.js', { sourceRoot: '/r' })), at(2, 0, { version: 3, sections: [at(0, 1, one('three.js'))] })] },
  },
  'missing-source': { inputSourceMap: { ...map, sources: [] } },
  'file-url-with-host': { inputSourceMap: one('file://host/a.js') },
  'bad-file-url': { inputSourceMap: one('file:///a%2Fb.js') },
  'webpack-root': { inputSourceMap: one('a.js', { sourceRoot: 'webpack://app' }) },
  'relative-root': { inputSourceMap: one('./a.js', { sourceRoot: '../root/' }) },
};

const cases = {};
for (const [name, variant] of Object.entries(variants)) cases[name] = (_compile, { which }) => tags(which, variant);
module.exports = cases;
