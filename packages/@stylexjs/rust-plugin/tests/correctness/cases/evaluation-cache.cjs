// Babel's evaluator caches failed declarations as unfinished, so a later read throws
// `Currently evaluating`, even after a skipped `||` or `&&` branch.

const H = "import * as stylex from '@stylexjs/stylex';\n";

function outcome(compile, code) {
  try {
    const r = compile(H + code);
    return { rules: r.metadata.stylex.map((x) => x[0]) };
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

const programs = {
  // A constant that met such a failure is evaluated again on its next read, which records it.
  'receiver-then-key-then-failed-name': "const n0 = Math.E;\nconst s1 = ('inherit' || `${n0}x`);\nexport const s = stylex.create({b: {textAlign: s1.charAt(), [s1]: 'left', insetInlineStart: Math.max(n0)}});",
};

const cases = {};
for (const [name, code] of Object.entries(programs)) cases[name] = (compile) => outcome(compile, code);
module.exports = cases;
