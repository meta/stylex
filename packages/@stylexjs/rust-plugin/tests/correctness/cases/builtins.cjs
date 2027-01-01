// Folded builtins give what Node gives.

const H = "import * as stylex from '@stylexjs/stylex';\n";

function out(compile, expr) {
  try {
    const r = compile(H + `export const s = stylex.create({a: {content: '"' + String(${expr}) + '"'}});\n`);
    return r.metadata.stylex.map((x) => x[1].ltr);
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

module.exports = {
  'array-search-from-index'(compile) {
    return [
      '[1, 2].includes(1, -1)',
      '[1, 2, 1].indexOf(1, -1)',
      '[1, 2].indexOf(1, -5)',
      '[1, 2, 1].lastIndexOf(1, 1)',
      '[1, 2, 1].lastIndexOf(1, -2.5)',
      '[1, 2, 1].lastIndexOf(1, -4)',
      '[1, 2, 1].lastIndexOf(1, undefined)',
      '[1, 2, 1].lastIndexOf(1)',
    ].map((expr) => out(compile, expr));
  },
  'splice-removed-elements'(compile) {
    return [
      '[2, 4, 6].splice(0, 1)[0]',
      '[2, 4, 6].splice(-2).join()',
      '[2, 4, 6].splice(1, 9, 8).join()',
      '[2, 4, 6].splice(1, undefined).length',
      '[2, 4, 6].splice().length',
    ].map((expr) => out(compile, expr));
  },
  'copy-within-overlap'(compile) {
    return [
      '[1, 2, 3, 4].copyWithin(1, 0).join()',
      '[1, 2, 3, 4].copyWithin(0, -3, -1).join()',
      '[1, 2, 3, 4].copyWithin(-1, 1, 0).join()',
    ].map((expr) => out(compile, expr));
  },
  'hex-strings-round-half-even'(compile) {
    return [out(compile, "Number('0x20000000000001')"), out(compile, "Number('0x20000000000003')"), out(compile, "Number('0b' + '1'.repeat(60))")];
  },
  'octal-string-long'(compile) {
    return out(compile, "Number('0o7777777777777777777777')");
  },
  'parse-int-radix-2'(compile) {
    return out(compile, "Number.parseInt('1'.repeat(70), 2)");
  },
  'is-well-formed'(compile) {
    return [out(compile, "'\\uD800'.isWellFormed()"), out(compile, "'ab'.isWellFormed()"), out(compile, "'\\uD83D\\uDE00'.isWellFormed()")];
  },
  'to-well-formed'(compile) {
    return out(compile, "'a\\uD800b'.toWellFormed().charCodeAt(1)");
  },
  'math-f16round'(compile) {
    return out(compile, 'Math.f16round(1.00048828125)');
  },
};
