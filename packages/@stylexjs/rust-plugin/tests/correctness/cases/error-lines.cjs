// The line an error points at: Babel's code frame (`> 3 | ...`), or the `loc` of
// transformSync's error, which has no frame.

const H = "import * as stylex from '@stylexjs/stylex';\n";

function line(compile, code) {
  try {
    compile(H + code);
    return 'compiled';
  } catch (e) {
    // Babel colors its frame when the terminal or CI asks for color.
    const frame = /^>\s*(\d+) \|/m.exec(String(e.message).replace(/\u001b\[[0-9;]*m/g, ''));
    return {
      message: String(e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, ''),
      line: e.loc != null ? e.loc.line : frame != null ? Number(frame[1]) : null,
    };
  }
}

const programs = {
  // Below the top level: keyframes() points at its declarator, the others at the call.
  'nested-keyframes': 'function f() {\n  const k = stylex.keyframes({to: {color: v}});\n}\n',
  'nested-position-try': 'function f() {\n  const p = stylex.positionTry({top: v});\n}\n',
  'nested-view-transition-class': 'function f() {\n  const t = stylex.viewTransitionClass({group: {x: v}});\n}\n',
  // Babel throws these as plain Errors: no frame.
  'define-vars-without-file-hash': "export const v = stylex.defineVars({a: 'red'});\n",
  'define-consts-without-file-hash': "export const c = stylex.defineConsts({a: 'red'});\n",
  'define-marker-without-file-hash': 'export const m = stylex.defineMarker();\n',
};

const cases = {};
for (const [name, code] of Object.entries(programs)) cases[name] = (compile) => line(compile, code);
module.exports = cases;
