// Early errors: oxs against Babel on every snippet in cases.cjs. Both must throw a SyntaxError
// at the same line and column, or neither. Messages may differ: they are the parser's, not
// StyleX's. Each snippet runs in five forms:
//   plain   after a StyleX import, as a .js file (Babel's flow and jsx plugins)
//   ts      the same as a .ts file (Babel's typescript plugin)
//   flow    `// @flow` plus a type annotation (Flow's parser, then blanking)
//   flowp   `// @flow` plus Flow-only syntax (Flow's parser, then blanking)
//           A Flow file follows hermes-parser, which Babel runs for Flow: where hermes-parser
//           accepts the file (it applies no strict-mode or module checks), oxs must too. Other
//           errors are Babel's flow plugin's, and so is a repeated regex flag, an error in every
//           mode that hermes-parser does not check.
//   lower   `// @flow` plus a `match` (lowered text, hermes-parser on Babel's side). hermes has
//           its own messages, so only "both throw or neither" counts here.
//
//   node tests/early/run.cjs [--show] [--json out.json]
// Exits 1 when a case differs that is not in KNOWN.

const fs = require('node:fs');
const path = require('node:path');

const ROOT = path.resolve(__dirname, '../..');
const SM = process.env.STYLEX_MAIN || path.resolve(__dirname, '../../../../..');
const babel = require(require.resolve('@babel/core', {paths: [SM]}));
const hermes = require.resolve('babel-plugin-syntax-hermes-parser', {paths: [SM]});
const oxs = require(process.env.OXS || path.join(ROOT, 'js/index.js'));
const cases = require('./cases.cjs');

// Differences we keep: Flow files with runtime syntax where Flow's or oxc's parser rejects what
// hermes-parser accepts.
const KNOWN = new Set(['lower regex-flags']);

const IMP = "import * as stylex from '@stylexjs/stylex';\n";
const forms = {
  plain: {pre: IMP, file: '/t/x.js', plugins: ['flow', 'jsx']},
  ts: {pre: IMP, file: '/t/x.ts', plugins: [['typescript', {}]]},
  flow: {pre: '// @flow\n' + IMP + 'const __t: number = 1;\n', file: '/t/x.js', plugins: ['flow', 'jsx'], asHermes: true},
  flowp: {pre: '// @flow\n' + IMP + 'type __T = ?number;\n', file: '/t/x.js', plugins: ['flow', 'jsx'], asHermes: true},
  lower: {pre: '// @flow\n' + IMP + "const __m = match (1) { 1 => 'a', _ => 'b' };\n", file: '/t/x.js', hermes: true},
};
// Babel names the file as path.resolve gives it (`D:\t\x.js` on Windows).
// Babel colors its code frames when CI or the terminal asks for color (a colored frame keeps
// trailing spaces). Colors are not output: they are taken off here, instead of forcing NO_COLOR,
// so the test runs in the environment it is given, CI included.
const plain = (m) => String(m).replace(/\u001b\[[0-9;]*m/g, '').replace(/[ \t]+$/gm, '');
const strip = (m) => plain(m).replace(/^(?:[A-Za-z]:)?[\\/]t[\\/]x\.(js|ts): /, '').split('\n')[0];
const tally = {};
const unexpected = [];
const known = [];
const knownSeen = new Set();
const ok = []; // stable ids of cases where oxs matches Babel
for (const [form, f] of Object.entries(forms)) {
  for (const [id, snippet] of cases) {
    if (form === 'ts' && /<div|type T/.test(snippet)) continue;
    const code = f.pre + snippet;
    let b = null, o = null, bLoc = null, oLoc = null;
    try {
      const opts = {filename: f.file, babelrc: false, configFile: false, sourceType: 'module'};
      if (f.hermes) babel.parseSync(code, {...opts, plugins: [hermes]});
      else babel.parseSync(code, {...opts, parserOpts: {plugins: f.plugins}});
    } catch (e) {
      b = strip(e.message);
      bLoc = e.loc ? `${e.loc.line}:${e.loc.column}` : null;
    }
    if (b != null && f.asHermes && !b.startsWith('Duplicate regular expression flag.')) {
      try {
        babel.parseSync(code, {filename: f.file, babelrc: false, configFile: false, sourceType: 'module', plugins: [hermes]});
        b = bLoc = null;
      } catch {}
    }
    try {
      oxs.transformSync(code, {filename: f.file});
    } catch (e) {
      o = strip(e.message);
      oLoc = e.loc ? `${e.loc.line}:${e.loc.column}` : null;
    }
    const same = f.hermes ? (b == null) === (o == null) : (b == null) === (o == null) && bLoc === oLoc;
    if (same) ok.push(`early > ${form} ${id}`);
    const k = same ? 'same' : b == null ? 'oxs-only' : o == null ? 'babel-only' : 'diff';
    tally[`${form} ${k}`] = (tally[`${form} ${k}`] || 0) + 1;
    if (!same) {
      const line = `${form.padEnd(6)} ${id.padEnd(28)} babel: ${b} @${bLoc}\n${' '.repeat(36)}oxs:   ${o} @${oLoc}`;
      if (KNOWN.has(`${form} ${id}`)) knownSeen.add(`${form} ${id}`);
      (KNOWN.has(`${form} ${id}`) ? known : unexpected).push(line);
    }
  }
}
// Cross-file: an imported .stylex file with an early error. Babel reports the imported file's
// error (`unknown: <message> (line:column)` and its code frame) at the import.
{
  const os = require('node:os');
  const pluginRoot = path.join(SM, 'packages/@stylexjs/babel-plugin');
  const stylexMod = require(path.join(pluginRoot, 'lib/index.js'));
  const plugin = stylexMod.default ?? stylexMod;
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'oxs-early-'));
  const main = path.join(dir, 'm.js');
  const code = IMP + "import {a} from './t.stylex';\nexport const s = stylex.create({x: {color: a}});\n";
  fs.writeFileSync(main, code);
  const opts = {unstable_moduleResolution: {type: 'experimental_crossFileParsing', rootDir: dir}};
  const bodies = [
    ['cross-export-redecl', 'export const a = 1;\nexport const a = 2;\n'],
    ['cross-let-redecl', 'let q = 1;\nlet q = 2;\nexport const a = "red";\n'],
    ['cross-break', 'break;\nexport const a = "red";\n'],
    ['cross-tokens', "const re = /[/]x/g, n = 0x1F + .5e3, s = `t ${n}`; // c\nconst q = 'Q'; /* b */\nconst q = 2;\n"],
    ['cross-missing-semicolon', 'export const a = 1 2;\n'],
    ['cross-unterminated-template', 'export const a = `abc\n'],
    ['cross-let-single-statement', 'if (x) let y = 1;\nexport const a = "red";\n'],
    ['cross-class-without-name', 'class { }\nexport const a = "red";\n'],
    ['cross-bigint-legacy-octal', 'export const a = 08n;\n'],
    ['cross-radix-digit', 'export const a = 0b2;\n'],
    ['cross-let-as-identifier', 'let = ;\nexport const a = "red";\n'],
  ];
  // The position in the first line, and the code frame below it.
  const where = (m) => m && m.replace(/^[^\n]*?(\(\d+:\d+\))\n/, '$1\n');
  for (const [id, body] of bodies) {
    fs.writeFileSync(path.join(dir, 't.stylex.js'), body);
    let b = null, o = null;
    try {
      babel.transformSync(code, {filename: main, babelrc: false, configFile: false, plugins: [[plugin, opts]]});
    } catch (e) {
      b = plain(e.message).replace(main + ': ', '');
    }
    try {
      oxs.transformSync(code, {...opts, filename: main});
    } catch (e) {
      o = plain(e.message);
    }
    const k = where(b) === where(o) ? 'same' : 'diff';
    if (k === 'same') ok.push(`early > cross ${id}`);
    tally[`cross ${k}`] = (tally[`cross ${k}`] || 0) + 1;
    if (k !== 'same') unexpected.push(`cross  ${id.padEnd(28)} babel: ${JSON.stringify(b)}\n${' '.repeat(36)}oxs:   ${JSON.stringify(o)}`);
  }
  fs.rmSync(dir, {recursive: true, force: true});
}
console.log(JSON.stringify(tally));
if (process.argv.includes('--json')) {
  fs.writeFileSync(process.argv[process.argv.indexOf('--json') + 1], JSON.stringify({tally, ok}, null, 2));
}
if (process.argv.includes('--show') && known.length) console.log('known:\n' + known.join('\n'));
// A KNOWN entry that matches again must leave the list, so the list cannot hide new differences.
for (const id of KNOWN) if (!knownSeen.has(id)) unexpected.push(`${id}: now matches Babel, remove it from KNOWN`);
if (unexpected.length) {
  console.log('unexpected:\n' + unexpected.join('\n'));
  process.exit(1);
}
