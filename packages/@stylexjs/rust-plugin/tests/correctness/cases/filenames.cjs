// The file name callbacks and debug data see: @babel/core resolves it against the working
// directory first (absolute, normalized, backslashes on Windows).

const path = require('node:path');

// The `data-style-src` attribute stylex.props() spreads into JSX in debug mode, for debug paths
// as Windows gives them (backslashes) and other characters JSX strings cannot escape. Babel
// prints the attribute's string literal as a JS string, escapes included.
const JSX = "import * as stylex from '@stylexjs/stylex';\nconst styles = stylex.create({base: {color: 'red'}});\nexport const A = () => <div {...stylex.props(styles.base)} />;\n";
function jsxAttr(compile, debugPath, extra = {}) {
  const r = compile(JSX, { filename: path.join(process.cwd(), 'src/a.js'), debug: true, debugFilePath: () => debugPath, ...extra });
  return /<div ([^\n]*?) ?\/>/.exec(r.code)?.[1];
}

module.exports = {
  'jsx-debug-path-other-characters'(compile) {
    return jsxAttr(compile, 'a"b&c{d}<e> \u00e9\u{1F600}\t\n\u2028');
  },
};
