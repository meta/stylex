// Folded builtins give what Node gives.

const H = "import * as stylex from '@stylexjs/stylex';\n";

function out(compile, expr, declarations = '') {
  try {
    const r = compile(H + declarations + `export const s = stylex.create({a: {content: '"' + String(${expr}) + '"'}});\n`);
    return r.metadata.stylex.map((x) => x[1].ltr);
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

module.exports = {
  'sort-comparator-direction'(compile) {
    return ['sort', 'toSorted'].flatMap((method) =>
      ['a > b', 'a < b', 'a - b', 'b - a'].map((comparison) =>
        out(compile, `[3, 2, 1].${method}((a, b) => ${comparison}).join()`),
      ),
    );
  },
  'split-by-utf16-units'(compile) {
    return [
      "'😀'.split('😀'[0]).length",
      "'😀'.split('😀'[0])[1].charCodeAt(0)",
      "'😀'.split('😀'[1])[0].charCodeAt(0)",
      "'a😀b😀'.split('😀', 2).join()",
      "'aaaa'.split('aa').length",
      "'abc'.split('', 0).length",
    ].map((expr) => out(compile, expr));
  },
  'array-index-order'(compile) {
    return ['keys', 'values', 'entries'].map((method) =>
      out(compile, `Object.${method}({z: 'a', 4294967295: 'b', 4294967294: 'c', '01': 'd', 1000000000: 'e', 0: 'f'}).join()`),
    );
  },
  'object-and-array-identity'(compile) {
    return [
      'Object.is(x, x)',
      'Object.is(x, alias)',
      'Object.is(x, {a: []})',
      'Object.is(x.a, alias.a)',
      'Object.is(x.a, [])',
      'Object.is(make(), make())',
      'Object.is(made, made)',
      'Object.is(make, make)',
      // Babel starts a fresh evaluation for each array element.
      '[x].includes(x)',
      '[x, x].map((v, i, a) => a[0] === a[1])[0]',
      'Object.is(NaN, NaN)',
      'Object.is(0, -0)',
    ].map((expr) => out(compile, expr, 'const x = {a: []}, alias = x, make = () => ({}), made = make();\n'));
  },
  'array-search-by-reference'(compile) {
    return [
      '[{}].map(v => [v].includes(v))[0]',
      '[{}].map(v => [{}].includes(v))[0]',
      '[{}].map(v => [{}, v].indexOf(v))[0]',
      '[[]].map(v => [v, [], v].lastIndexOf(v))[0]',
      '[{}].map((v, i, a) => a.includes(v))[0]',
    ].map((expr) => out(compile, expr));
  },
  'reassembled-utf16'(compile) {
    return [
      "'😀'.split('').join('') === '😀'",
      "Array.from('😀'.split('').join('')).length",
      "'😀'.slice(0, 1) + '😀'.slice(1) === '😀'",
      "'😀'.charAt(0).concat('😀'.charAt(1)) === '😀'",
      "`${'😀'[0]}${'😀'[1]}` === '😀'",
      "String.fromCodePoint(55357, 56832) === '😀'",
      "('😀'[1] + '😀'[0]).repeat(2).slice(1, -1) === '😀'",
      "['😀'[1], '😀'[0]].join('').charCodeAt(0)",
    ].map((expr) => out(compile, expr));
  },
  'sparse-callbacks'(compile) {
    return [
      "Array(2).map(() => '1').join('').length",
      "[undefined, undefined].map(() => '1').join('').length",
      "Array(3).fill('x', 1, 2).map((v, i) => i).join('-')",
      'Array(2).filter(() => true).length',
      'Array(2).every(() => false)',
      'Array(2).some(() => true)',
      'Array(2).findIndex(v => v === undefined)',
      'Array(2).reduce(n => n + 1, 0)',
      'Array(2).concat(4).reduceRight((n, v) => n + v)',
      'Array(2).reduce((n, v) => n + v)',
    ].map((expr) => out(compile, expr));
  },
  'sparse-properties'(compile) {
    return [
      'Array(2).includes(undefined)',
      'Array(2).indexOf(undefined)',
      'Array(2).concat(undefined).indexOf(undefined)',
      '[undefined].concat(Array(2)).lastIndexOf(undefined)',
      'Array(2)[1] === undefined',
      '0 in Array(2)',
      'Array(2).hasOwnProperty(0)',
      'Object.hasOwn(Array(2), 1)',
      'Object.keys(Array(3).fill(1, 1, 2)).join()',
      'Object.getOwnPropertyNames(Array(2)).join()',
    ].map((expr) => out(compile, expr));
  },
  'sparse-copies'(compile) {
    return [
      'Object.keys(Array(3).map(() => 1).slice(1)).length',
      'Object.keys(Array(2).concat(1).reverse()).join()',
      'Object.keys(Array(2).concat(1).copyWithin(2, 0)).length',
      'Object.keys(Array(2).splice(0, 1)).length',
      'Object.keys(Array(2).concat(2, undefined, 1).sort()).join()',
      'Array(2).concat(1).flat().length',
      '[1].flatMap(() => Array(2)).length',
      'Object.keys(Array.from(Array(2))).length',
      'Object.keys(Array(2).toReversed()).length',
      'Object.keys(Array(2).toSpliced()).length',
      'Object.keys(Array(2).toSorted()).length',
      'Object.keys(Array(2).with(0, 1)).length',
    ].map((expr) => out(compile, expr));
  },
  'own-length'(compile) {
    return [
      "[1, 2].hasOwnProperty('length')",
      "Array(2).hasOwnProperty('length')",
      "'hi'.hasOwnProperty('length')",
      "Object.keys([1, 2]).includes('length')",
    ].map((expr) => out(compile, expr));
  },
  'replace-substitutions'(compile) {
    return [
      "'abc'.replace('b', \"$'\")",
      "'abc'.replace('b', '$`')",
      "'ababa'.replaceAll('b', \"[$`|$&|$']\")",
      "'abc'.replace('b', \"$$'-$&-$1-$$-$\")",
      "'abc'.replace('b', () => \"$'\")",
    ].map((expr) => out(compile, expr));
  },
  'replace-utf16'(compile) {
    return [
      "'😀'.replaceAll('', 'x').length",
      "'😀'.replaceAll('', 'x').charCodeAt(2)",
      "'😀'.replaceAll('', (m, i) => String(i)).charCodeAt(2)",
      "'😀'.replace('\\uD83D', 'x').charCodeAt(0)",
      "'😀'.replaceAll('', '').codePointAt(0)",
      "'😀'.replace('', 'x').length",
    ].map((expr) => out(compile, expr));
  },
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
