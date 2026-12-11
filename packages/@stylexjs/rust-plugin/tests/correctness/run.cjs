// Behavior checks against the Babel plugin at main: host callbacks, watch-mode staleness, lone
// surrogates, folding, and other cases the Babel suite does not cover. Each case runs with
// Babel and the plugin, oxs's transformSync, and oxs's Babel plugin (js/babel.js), and records
// what it saw. A case passes when both oxs forms see what Babel sees, as is or semantically:
// code reprinted without comments (object literals spread into object literals inlined). A case module marked `stylexFirst` also passes when they see what Babel sees
// with its plugin first, in a pass of its own (first.cjs): the contract of js/babel.js with
// other plugins in the pass.
//
//   node tests/correctness/run.cjs [--show] [--only <substring>] [--json out.json]
// Exits 1 when a case differs. Ids are `correctness > <group> > <case>`.

const fs = require('node:fs');
const path = require('node:path');
const util = require('node:util');
const { whereDeep } = require('../syntax-error.cjs');

const ROOT = path.resolve(__dirname, '../..');
const SM = process.env.STYLEX_MAIN || path.resolve(__dirname, '../../../../..');
const babel = require(require.resolve('@babel/core', { paths: [SM] }));
const babelPlugin = require(path.join(SM, 'packages/@stylexjs/babel-plugin/lib/index.js'));
const oxs = require(process.env.OXS || path.join(ROOT, 'js/index.js'));
const oxsBabelPlugin = require(path.join(path.dirname(require.resolve(process.env.OXS || path.join(ROOT, 'js/index.js'))), 'babel.js'));

const args = process.argv.slice(2);
const flag = (name) => {
  const i = args.indexOf(name);
  return i < 0 ? null : args[i + 1];
};
const show = args.includes('--show');
const only = flag('--only');
const jsonOut = flag('--json');

const FILE = '/app/src/a.js';

const { canonCode } = require('./canon.cjs');
// Babel colors its code frames when the terminal or CI asks for color; the colors are not output.
const ANSI = /\u001b\[[0-9;]*m/g;
function canon(v) {
  if (typeof v === 'string') {
    v = v.replace(ANSI, '');
    return v.includes('\n') || /[;{}]/.test(v) ? canonCode(v) ?? v : v;
  }
  if (Array.isArray(v)) return v.map(canon);
  if (v != null && typeof v === 'object') return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, canon(x)]));
  return v;
}

function viaBabel(plugin) {
  return (code, opts = {}) => {
    const filename = opts.filename || FILE;
    const { filename: _f, ...rest } = opts;
    const r = babel.transformSync(code, {
      filename,
      babelrc: false,
      configFile: false,
      parserOpts: { plugins: /\.tsx?$/.test(filename) ? ['typescript', 'jsx'] : ['jsx', 'flow'] },
      plugins: [[plugin, rest]],
    });
    return { code: r.code, metadata: r.metadata };
  };
}

// What else a case may need from each side.
const extras = {
  babel: { processStylexRules: babelPlugin.processStylexRules },
  oxs: { processStylexRules: oxs.processStylexRules },
  'oxs-babel': { processStylexRules: oxs.processStylexRules },
};

const compilers = {
  babel: viaBabel(babelPlugin),
  oxs: (code, opts = {}) => oxs.transformSync(code, { ...opts, filename: opts.filename || FILE }),
  'oxs-babel': viaBabel(oxsBabelPlugin),
};

const groups = fs
  .readdirSync(path.join(__dirname, 'cases'))
  .filter((f) => f.endsWith('.cjs'))
  .sort()
  .map((f) => [f.replace(/\.cjs$/, ''), require(path.join(__dirname, 'cases', f))]);

const ok = [];
const differences = [];
for (const [group, cases] of groups) {
  for (const [name, run] of Object.entries(cases)) {
    const id = `correctness > ${group} > ${name}`;
    if (only && !id.includes(only)) continue;
    const seen = {};
    for (const [which, compile] of Object.entries(compilers)) {
      try {
        seen[which] = run(compile, { which, ...extras[which] });
      } catch (e) {
        seen[which] = { caseThrew: String((e && e.stack) || e).split('\n').slice(0, 3).join(' | ') };
      }
    }
    // Parse errors match by position (tests/syntax-error.cjs).
    let same = ['oxs', 'oxs-babel'].every((w) => util.isDeepStrictEqual(whereDeep(seen[w]), whereDeep(seen.babel)));
    if (!same) {
      const refs = [canon(whereDeep(seen.babel))];
      if (cases.stylexFirst) {
        for (const which of ['babel-first', 'babel-alone']) {
          try {
            refs.push(canon(whereDeep(run(compilers.babel, { which, ...extras.babel }))));
          } catch {}
        }
      }
      same = ['oxs', 'oxs-babel'].every((w) => refs.some((r) => util.isDeepStrictEqual(canon(whereDeep(seen[w])), r)));
    }
    // A case that throws under Babel is broken, however the other forms fail.
    if (seen.babel && seen.babel.caseThrew) same = false;
    if (same) ok.push(id);
    else differences.push({ id, ...seen });
    if (show || !same) {
      console.log(`${same ? 'ok  ' : 'DIFF'} ${id}`);
      if (!same) for (const w of Object.keys(compilers)) console.log(`     ${w.padEnd(9)} ${JSON.stringify(seen[w])}`);
    }
  }
}
console.log(`correctness: ${ok.length}/${ok.length + differences.length} match Babel`);
if (jsonOut) fs.writeFileSync(jsonOut, JSON.stringify({ ok, differences }, null, 2));
// Every case file loaded: fewer cases than this means a group went missing.
const MIN_CASES = 80;
if (!only && ok.length + differences.length < MIN_CASES) console.log(`correctness: expected at least ${MIN_CASES} cases`);
process.exitCode = differences.length || (!only && ok.length < MIN_CASES) ? 1 : 0;
