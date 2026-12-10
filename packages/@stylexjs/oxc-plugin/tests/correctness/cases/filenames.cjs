// The file name callbacks and debug data see: @babel/core resolves it against the working
// directory first (absolute, normalized, backslashes on Windows).

const path = require('node:path');

const CODE = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {color: 'red'}});\n";

function seen(compile, filename) {
  const got = [];
  const r = compile(CODE, {
    filename,
    debug: true,
    debugFilePath: (f) => {
      // Relative to the working directory, so no machine path shows; how it came is kept.
      got.push(path.isAbsolute(f) ? `${path.relative(process.cwd(), f)} (absolute)` : `${f} (as given)`);
      return 'dbg';
    },
  });
  return { got, debug: /\$\$css: ("[^"]*"|true)/.exec(r.code)?.[1] };
}

// The `data-style-src` attribute stylex.props() spreads into JSX in debug mode, for debug paths
// as Windows gives them (backslashes) and other characters JSX strings cannot escape. Babel
// prints the attribute's string literal as a JS string, escapes included.
const JSX = "import * as stylex from '@stylexjs/stylex';\nconst styles = stylex.create({base: {color: 'red'}});\nexport const A = () => <div {...stylex.props(styles.base)} />;\n";
function jsxAttr(compile, debugPath, extra = {}) {
  const r = compile(JSX, { filename: path.join(process.cwd(), 'src/a.js'), debug: true, debugFilePath: () => debugPath, ...extra });
  return /<div ([^\n]*?) ?\/>/.exec(r.code)?.[1];
}

module.exports = {
  'jsx-debug-path-with-backslashes'(compile) {
    return jsxAttr(compile, 'fuzz-app:src\\components\\Card.js');
  },
  'jsx-debug-path-dev'(compile) {
    return jsxAttr(compile, 'fuzz-app:src\\components\\Card.js', { dev: true });
  },
  'jsx-debug-path-other-characters'(compile) {
    return jsxAttr(compile, 'a"b&c{d}<e> \u00e9\u{1F600}\t\n\u2028');
  },
  relative(compile) {
    return seen(compile, 'src/components/a.js');
  },
  'dot-segments'(compile) {
    return seen(compile, './src/../src/components/./a.js');
  },
  'mixed-separators'(compile) {
    return seen(compile, path.join(process.cwd(), 'src') + '/components/a.js');
  },
};
