// Error lines and debug data count every JS line terminator, as Babel's locations do.

const H = "import * as stylex from '@stylexjs/stylex';";

function errorLine(compile, code) {
  try {
    compile(code);
    return 'compiled';
  } catch (e) {
    // Babel colors its frame under CI and FORCE_COLOR.
    const m = String(e && e.message).replace(/\u001b\[[0-9;]*m/g, '');
    const frame = (m.match(/^> +(\d+) \|/m) || [])[1];
    return { line: frame != null ? Number(frame) : e.loc ? e.loc.line : null };
  }
}

function debugLines(compile, code) {
  const r = compile(code, { filename: '/app/src/a.js', debug: true, enableDebugDataProp: true, enableDevClassNames: false });
  return (r.code.match(/\$\$css: "[^"]*"/g) || []).map((s) => s.slice(8, -1));
}

const SEPS = { cr: '\r' };
const cases = {};
for (const [name, sep] of Object.entries(SEPS)) {
  cases[`unbound-create-after-${name}`] = (compile) => errorLine(compile, `${H}${sep}  stylex.create({});`);
  cases[`unbound-create-two-${name}`] = (compile) => errorLine(compile, `${H}${sep}${sep}x;${sep}stylex.create({a: {}});`);
  cases[`debug-data-${name}`] = (compile) =>
    debugLines(compile, `${H}${sep}export const s = stylex.create({${sep}a: {color: 'red'},${sep}${sep}b: {color: 'blue'}});`);
}

module.exports = cases;
