// Watch mode: a long-lived process sees package.json and file changes between transforms, as
// Babel does (it reads the file system on every transform).

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const H = "import * as stylex from '@stylexjs/stylex';\n";
const TOKENS = H + "export const c = stylex.defineVars({x: 'red'});\n";
const USE = H + "import {c} from './tokens.stylex';\nexport const s = stylex.create({a: {color: c.x}});\n";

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
  // Same-length names, so only the content changes, within the file system's time granularity.
  'package-rename-changes-import-hash'(compile) {
    const root = project({ 'package.json': pkg('one'), 'tokens.stylex.js': TOKENS });
    const opts = commonJS(root, 'a.js');
    const seen = [css(compile, USE, opts)];
    write(root, 'package.json', pkg('two'));
    seen.push(css(compile, USE, opts));
    write(root, 'package.json', pkg('one'));
    seen.push(css(compile, USE, opts));
    return seen;
  },
  'package-rename-changes-definition-hash'(compile) {
    const root = project({ 'package.json': pkg('one'), 'tokens.stylex.js': TOKENS });
    const opts = commonJS(root, 'tokens.stylex.js');
    const seen = [css(compile, TOKENS, opts)];
    write(root, 'package.json', pkg('two'));
    seen.push(css(compile, TOKENS, opts));
    return seen;
  },
  'package-rename-longer-name'(compile) {
    const root = project({ 'package.json': pkg('one'), 'tokens.stylex.js': TOKENS });
    const opts = commonJS(root, 'tokens.stylex.js');
    const seen = [css(compile, TOKENS, opts)];
    write(root, 'package.json', pkg('a-much-longer-name'));
    seen.push(css(compile, TOKENS, opts));
    return seen;
  },
  'package-json-added-closer'(compile) {
    const root = project({ 'package.json': pkg('outer'), 'lib/tokens.stylex.js': TOKENS });
    const opts = commonJS(root, 'lib/a.js');
    const seen = [css(compile, USE, opts)];
    write(root, 'lib/package.json', pkg('inner'));
    seen.push(css(compile, USE, opts));
    fs.unlinkSync(path.join(root, 'lib/package.json'));
    seen.push(css(compile, USE, opts));
    return seen;
  },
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
  'theme-file-added-earlier-candidate'(compile) {
    const root = project({ 'package.json': pkg('one'), 'tokens.stylex.ts': TOKENS });
    const opts = commonJS(root, 'a.js');
    const seen = [css(compile, USE, opts)];
    write(root, 'tokens.stylex.js', TOKENS);
    seen.push(css(compile, USE, opts));
    fs.unlinkSync(path.join(root, 'tokens.stylex.js'));
    seen.push(css(compile, USE, opts));
    return seen;
  },
  'theme-file-removed'(compile) {
    const root = project({ 'package.json': pkg('one'), 'tokens.stylex.js': TOKENS });
    const opts = commonJS(root, 'a.js');
    const seen = [css(compile, USE, opts)];
    fs.unlinkSync(path.join(root, 'tokens.stylex.js'));
    seen.push(css(compile, USE, opts));
    write(root, 'tokens.stylex.js', TOKENS);
    seen.push(css(compile, USE, opts));
    return seen;
  },
  'debug-name-follows-package-rename'(compile) {
    const root = project({ 'package.json': pkg('one') });
    const code = H + "export const s = stylex.create({a: {color: 'red'}});\nexport const p = stylex.props(s.a);\n";
    const opts = commonJS(root, 'src/a.js', { debug: true, dev: false });
    const out = () => {
      try {
        return compile(code, opts).code.match(/data-style-src[^,}]*|"[^"]*:src\/a\.js[^"]*"/g);
      } catch (e) {
        return `threw: ${String(e.message).split('\n')[0]}`;
      }
    };
    const seen = [out()];
    write(root, 'package.json', pkg('two'));
    seen.push(out());
    return seen;
  },
};
