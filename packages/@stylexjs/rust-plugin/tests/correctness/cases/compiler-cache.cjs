// Options that differ only in classNamePrefix share one cached compiler. Eight prefixes in a
// row also reach it through the cache key once a prefix leaves the recent-options slots.

const code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {color: 'red', padding: 4}});\n";

module.exports = {
  'class-name-prefix-per-transform': (compile) =>
    ['a', 'b', 'c', 'd', 'e', 'f', 'a', 'b'].map((classNamePrefix) => compile(code, { classNamePrefix }).metadata.stylex.map((r) => r[0])),
};
