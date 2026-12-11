// Options that differ only in a string classNamePrefix share one cached compiler (js/main.js), and
// each transform passes its own prefix. Eight prefixes in a row reach that compiler through the
// recent-options slots and, once a prefix has left them, through the cache key.

const code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {color: 'red', padding: 4}});\n";

module.exports = {
  'class-name-prefix-per-transform': (compile) =>
    ['a', 'b', 'c', 'd', 'e', 'f', 'a', 'b'].map((classNamePrefix) => compile(code, { classNamePrefix }).metadata.stylex.map((r) => r[0])),
};
