// Watch mode: a long-lived process sees package.json and file changes between transforms, as
// Babel does (it reads the file system on every transform).

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const H = "import * as stylex from '@stylexjs/stylex';\n";
const TOKENS = H + "export const c = stylex.defineVars({x: 'red'});\n";

function project(files) {
  const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'oxs-watch-')));
  for (const [rel, text] of Object.entries(files)) write(root, rel, text);
  return root;
}
function write(root, rel, text) {
  fs.mkdirSync(path.dirname(path.join(root, rel)), { recursive: true });
  fs.writeFileSync(path.join(root, rel), text);
}
const pkg = (name) => JSON.stringify({ name });

function css(compile, code, opts) {
  try {
    return compile(code, opts).metadata.stylex.map((r) => r[1].ltr).join(' ');
  } catch (e) {
    return `threw: ${String(e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*: /, '')}`;
  }
}
const commonJS = (root, file, extra = {}) => ({
  filename: path.join(root, file),
  unstable_moduleResolution: { type: 'commonJS', rootDir: root },
  ...extra,
});

module.exports = {
  'package-json-becomes-invalid'(compile) {
    const root = project({ 'package.json': pkg('one'), 'tokens.stylex.js': TOKENS });
    const opts = commonJS(root, 'tokens.stylex.js');
    const seen = [css(compile, TOKENS, opts)];
    write(root, 'package.json', '{"name": ');
    // Babel logs the parse error. Keep the test output clean.
    const log = console.error;
    console.error = () => {};
    try {
      seen.push(css(compile, TOKENS, opts));
    } finally {
      console.error = log;
    }
    write(root, 'package.json', pkg('one'));
    seen.push(css(compile, TOKENS, opts));
    return seen;
  },
};
