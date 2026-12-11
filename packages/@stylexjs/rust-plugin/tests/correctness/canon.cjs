// Code compared for meaning, not layout: tests/correctness/run.cjs and js/test/babel-pipeline.cjs.

const path = require('node:path');

const SM = process.env.STYLEX_MAIN || path.resolve(__dirname, '../../../../..');
const need = (n) => require(require.resolve(n, { paths: [SM] }));
const parser = need('@babel/parser');
const generate = need('@babel/generator').default;
const t = need('@babel/types');
const isProto = (k) => (k.type === 'Identifier' && k.name === '__proto__') || (k.type === 'StringLiteral' && k.value === '__proto__');
// JS text reprinted without comments, `{...{a: 1}, b}` as `{a: 1, b}` and without JSX text JSX
// drops; null when it does not parse.
function canonCode(code) {
  for (const plugins of [['jsx', ['flow', { all: true }]], ['jsx', 'typescript'], ['typescript']]) {
    let ast;
    try {
      ast = parser.parse(code, { sourceType: 'unambiguous', plugins });
    } catch {
      continue;
    }
    t.traverseFast(ast, (n) => {
      // JSX drops text that is only white space with a line break in it.
      if (n.type === 'JSXElement' || n.type === 'JSXFragment') n.children = n.children.filter((c) => !(c.type === 'JSXText' && /^\s*$/.test(c.value) && /[\n\r]/.test(c.value)));
      if (n.type !== 'ObjectExpression') return;
      n.properties = n.properties.flatMap((p) =>
        p.type === 'SpreadElement' && p.argument.type === 'ObjectExpression' && p.argument.properties.every((q) => q.type === 'ObjectProperty' && (q.computed || !isProto(q.key))) ? p.argument.properties : [p],
      );
    });
    return generate(ast, { comments: false }).code;
  }
  return null;
}

module.exports = { canonCode };
