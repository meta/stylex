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

module.exports = {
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
