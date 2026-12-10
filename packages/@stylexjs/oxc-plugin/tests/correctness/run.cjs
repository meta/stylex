// Behavior checks against the Babel plugin at main: host callbacks, watch-mode staleness, lone
// surrogates, folding, and other cases the Babel suite does not cover. Each case runs with
// Babel and the plugin, oxs's transformSync, and oxs's Babel plugin (js/babel.js), and records
// what it saw. A case passes when both oxs forms see what Babel sees.
//
//   node tests/correctness/run.cjs [--show] [--only <substring>] [--json out.json]
// Exits 1 when a case differs. Ids are `correctness > <group> > <case>`.

const fs = require('node:fs');
const path = require('node:path');
const util = require('node:util');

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
    const same = ['oxs', 'oxs-babel'].every((w) => util.isDeepStrictEqual(seen[w], seen.babel));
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
process.exitCode = differences.length ? 1 : 0;
