// Comments above the file's first statement when the compiler adds imports at the top
// (runtime injection), and when the injection import merges into one the file has. Also a
// comment left after an unused create() the compiler removes.
// Only the Babel output's layout is compared, so the transformSync form runs through the
// package's Babel plugin too.

const path = require('node:path');

const ROOT = path.resolve(__dirname, '../../..');
const SM = process.env.STYLEX_MAIN || path.resolve(ROOT, '../../..');
const babel = require(require.resolve('@babel/core', { paths: [SM] }));
const oxsBabel = require(path.join(path.dirname(require.resolve(process.env.OXS || path.join(ROOT, 'js/index.js'))), 'babel.js'));

const body = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {color: 'red'}});\n";

function printed(compile, which, code, options) {
  const opts = { filename: '/app/src/a.js', ...options };
  try {
    if (which !== 'oxs') return compile(code, opts).code;
    return babel.transformSync(code, {
      filename: opts.filename,
      babelrc: false,
      configFile: false,
      parserOpts: { plugins: ['jsx', 'flow'] },
      plugins: [[oxsBabel, options]],
    }).code;
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

const tops = {
  'two-comments': '// a\n\n// b',
};

const cases = {};
for (const [name, top] of Object.entries(tops)) {
  cases[`${name}-inject`] = (compile, { which }) => printed(compile, which, `${top}\n${body}`, { runtimeInjection: true });
  // Two comments with a blank line between them above a merged import lose the blank line
  // (comment placement, DIFFERENCES.md).
  if (name === 'two-comments') continue;
  cases[`${name}-inject-merged`] = (compile, { which }) =>
    printed(compile, which, `${top}\nimport "@stylexjs/stylex/lib/stylex-inject";\n${body}`, { runtimeInjection: true });
}
// fuzz2's shapes for the same regression: a named runtime module the file already imports bare,
// and a CommonJS StyleX import.
cases['flow-block-inject-named-runtime-merged'] = (compile, { which }) =>
  printed(compile, which, "/* @flow strict */\nimport 'my-runtime';\nconst sx = require('stylex');\nexport const s = sx.create({a: {color: 'red'}});\n", {
    runtimeInjection: { from: 'my-runtime', as: 'inject' },
    importSources: ['stylex'],
  });
cases['flow-line-inject-string-merged-named-source'] = (compile, { which }) =>
  printed(compile, which, "// @flow\nimport '@stylexjs/stylex/lib/stylex-inject';\nimport { css } from 'react-strict-dom';\nexport const s = css.create({a: {color: 'red'}});\n", {
    runtimeInjection: '@stylexjs/stylex/lib/stylex-inject',
    importSources: [{ from: 'react-strict-dom', as: 'css' }],
  });
const removed = {
  'removed-create-then-block-comment': "import {create} from '@stylexjs/stylex';\nconst styles =\n  create({}); /* note */\n",
};
for (const [name, code] of Object.entries(removed)) cases[name] = (compile, { which }) => printed(compile, which, code, {});
module.exports = cases;
