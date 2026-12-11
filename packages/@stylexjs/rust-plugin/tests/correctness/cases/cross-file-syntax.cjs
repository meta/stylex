// A syntax error in a file read for cross-file parsing: Babel throws its parser's SyntaxError,
// with that file's position as `loc` and code BABEL_PARSE_ERROR.

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const root = fs.mkdtempSync(path.join(os.tmpdir(), 'oxs-cross-syntax-'));
fs.mkdirSync(path.join(root, 'src'));
fs.writeFileSync(path.join(root, 'package.json'), '{"name":"app"}');
const MAIN = "import * as stylex from '@stylexjs/stylex';\nimport { x } from './broken.stylex';\nexport const s = stylex.create({a: {color: x}});\n";

let n = 0;
function thrown(compile, body, options = {}) {
  // A new file name each time, so no cache sees an older body.
  const file = path.join(root, 'src', `broken${++n}.stylex.js`);
  fs.writeFileSync(file, body);
  try {
    compile(MAIN.replace('./broken.stylex', `./broken${n}.stylex`), {
      filename: path.join(root, 'src', 'a.js'),
      unstable_moduleResolution: { type: 'experimental_crossFileParsing', rootDir: root },
      ...options,
    });
    return 'compiled';
  } catch (e) {
    return {
      message: String(e.message).replace(/^.*?a\.js: /, '').replace(/broken\d+/g, 'broken'),
      loc: e.loc && { line: e.loc.line, column: e.loc.column, index: e.loc.index },
      code: e.code,
      type: e.constructor.name,
    };
  }
}

const bodies = {
  'unexpected-token': 'export const x = ;',
};

const cases = {};
for (const [name, body] of Object.entries(bodies)) cases[name] = (compile) => thrown(compile, body);
// Babel deopts on any imported file that parses, before it evaluates anything there: an env
// function the file calls is never called.
cases['env-call-in-parsed-file'] = (compile) => {
  let calls = 0;
  const boom = () => {
    calls++;
    throw new Error('boom');
  };
  const body = "import * as stylex from '@stylexjs/stylex';\nexport const x = stylex.env.boom();\n";
  const r = thrown(compile, body, { env: { boom } });
  return { message: typeof r === 'string' ? r : r.message.split('\n')[0], calls };
};
module.exports = cases;
