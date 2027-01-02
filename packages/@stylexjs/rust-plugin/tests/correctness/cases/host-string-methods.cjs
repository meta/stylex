// String methods that use Node's ICU data or regular expression engine.

const H = "import * as stylex from '@stylexjs/stylex';\n";

function rules(compile, expr) {
  try {
    const r = compile(`${H}export const s = stylex.create({a: {content: String(${expr})}});\n`, { filename: '/app/src/a.js' });
    return r.metadata.stylex.map((x) => x[1].ltr);
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^.*?a\.js: /, '') };
  }
}

const exprs = {
  'match-capture': "'abc'.match('a(b)')[1]",
  'match-index': "'abc'.match('b').index",
  'match-named-group': "'abc'.match('(?<letter>b)').groups.letter",
  'match-array': "Array.isArray('abc'.match('b'))",
  'match-keys': "Object.keys('abc'.match('b')).join()",
  'match-copy-within': "'abc'.match('a(b)').copyWithin(0, 1).input",
  'match-callback': "'abc'.match('b').map((s, i, a) => a.index).join()",
  'match-concat': "[].concat('red'.match('(r)ed')).join('')",
  'match-from': "Array.from('red'.match('(r)ed')).join('')",
  'match-null': "'abc'.match('z') === null",
  'search-pattern': "'abc'.search('[bc]')",
  'search-utf16': "'😀x'.search('x')",
  'search-missing': "'abc'.search('z')",
  'search-invalid': "'abc'.search('[')",
  'nfkd-hangul': "'한'.normalize('NFKD').length",
  'bad-form-non-ascii': "'é'.normalize('X')",
  'locale-compare-options': "'a'.localeCompare('A', undefined, {sensitivity: 'base'})",
  'locale-uppercase': "'i'.toLocaleUpperCase('tr')",
  'locale-lowercase': "'I'.toLocaleLowerCase(['tr'])",
  'locale-invalid': "'i'.toLocaleUpperCase('bad-locale-!')",
  'sort-locale-compare': "['b', 'ä', 'a', 'Z'].sort((x, y) => x.localeCompare(y)).join()",
};

const cases = {};
cases['match-fallbacks'] = (compile) =>
  compile(H + "export const s = stylex.create({a: {color: 'darkred'.match('dark(red)')}});\n").metadata.stylex;
for (const [name, expr] of Object.entries(exprs)) cases[name] = (compile) => rules(compile, expr);
module.exports = cases;
