// Files named through a symlinked directory (a junction on Windows). Babel resolves imports to
// real paths (`fs.realpathSync` in `moduleResolve`) and relativizes them from file names as
// given, for import rewrites, var hashes and debug names alike.

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const H = "import * as stylex from '@stylexjs/stylex';\n";
const TOKENS = H + "export const c = stylex.defineVars({x: 'red'});\n";

function project() {
  const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'oxs-symlink-')));
  fs.mkdirSync(path.join(root, 'real/src'), { recursive: true });
  fs.mkdirSync(path.join(root, 'real/lib'), { recursive: true });
  fs.writeFileSync(path.join(root, 'real/lib/tokens.stylex.js'), TOKENS);
  fs.symlinkSync(path.join(root, 'real'), path.join(root, 'link'), process.platform === 'win32' ? 'junction' : 'dir');
  return root;
}

function run(compile, file, code, opts) {
  const root = project();
  const hide = (s) => String(s).split(root).join('$ROOT').split(root.replace(/\\/g, '/')).join('$ROOT');
  try {
    const out = compile(code, { filename: path.join(root, file), ...opts(root) });
    const imports = [...out.code.matchAll(/from ['"]([^'"]*)['"]/g)].map((m) => hide(m[1]));
    const debug = [...out.code.matchAll(/\$\$css: ("[^"]*")/g)].map((m) => hide(m[1]));
    return { imports, debug, css: out.metadata.stylex.map((r) => hide(r[1].ltr)) };
  } catch (e) {
    return { threw: hide(String(e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '')) };
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
}

const USE = H + "import {c} from '../lib/tokens.stylex.js';\nexport const s = stylex.create({a: {color: c.x}});\n";
const ALIAS = H + "import {c} from '@lib/tokens.stylex';\nexport const s = stylex.create({a: {color: c.x}});\n";
const commonJS = (base) => (root) => ({ unstable_moduleResolution: { type: 'commonJS', rootDir: path.join(root, base) } });
const rewrite = (root) => ({ ...commonJS('')(root), rewriteAliases: true, aliases: { '@lib/*': [path.join(root, 'link/lib/*')] } });

module.exports = {
  'relative-import-from-the-link'(compile) {
    return run(compile, 'link/src/a.js', USE, rewrite);
  },
  'relative-import-from-the-real-dir'(compile) {
    return run(compile, 'real/src/a.js', USE, rewrite);
  },
  'absolute-alias-from-the-real-dir'(compile) {
    return run(compile, 'real/src/a.js', ALIAS, rewrite);
  },
  'var-hash-with-root-at-the-link'(compile) {
    return run(compile, 'link/src/a.js', USE, commonJS('link'));
  },
  'var-hash-with-root-at-the-real-dir'(compile) {
    return run(compile, 'link/src/a.js', USE, commonJS('real'));
  },
  'debug-names-with-root-at-the-link'(compile) {
    return run(compile, 'link/src/a.js', USE, (root) => ({ ...commonJS('link')(root), dev: true, debug: true }));
  },
};
