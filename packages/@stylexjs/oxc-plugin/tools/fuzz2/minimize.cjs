#!/usr/bin/env node
'use strict';
// Shrinks one fuzz2 program while it keeps its difference (same bucket and errors).
//   node tools/fuzz2/minimize.cjs --seed S --case N [--oxs-pkg DIR]
//   node tools/fuzz2/minimize.cjs --file <out>/cases/<sig>.json   (the program a run saved)
// Drops lines, then comma-separated parts of lines, and prints the smallest program.
const path = require('node:path');
const { gen } = require('./gen.cjs');
const { createDiffer } = require('./differ.cjs');

const argv = process.argv.slice(2);
const arg = (k, d) => (argv.includes(k) ? argv[argv.indexOf(k) + 1] : d);
const pkg = path.resolve(__dirname, '../..');
const differ = createDiffer({ pkg, oxsPkg: arg('--oxs-pkg', pkg) });
const c = arg('--file') ? JSON.parse(require('node:fs').readFileSync(arg('--file'), 'utf8')).program : gen(arg('--seed'), Number(arg('--case')));
const key = (r) => `${r.primary}|${r.detail && r.detail.error ? JSON.stringify(r.detail.error) : ''}`;
const target = key(differ.evaluate(c));
console.error(`target ${target}`);
const same = (code) => {
  try {
    return key(differ.evaluate({ ...c, code })) === target;
  } catch {
    return false;
  }
};
let lines = c.code.split('\n');
for (let changed = true; changed; ) {
  changed = false;
  for (let i = lines.length - 1; i >= 0; i--) {
    const next = [...lines.slice(0, i), ...lines.slice(i + 1)];
    if (same(next.join('\n'))) {
      lines = next;
      changed = true;
    }
  }
  // inside a line: drop `, ...` separated parts (object entries, arguments)
  for (let i = 0; i < lines.length; i++) {
    const parts = lines[i].split(', ');
    for (let j = parts.length - 1; j > 0 && parts.length > 1; j--) {
      const p2 = [...parts.slice(0, j), ...parts.slice(j + 1)];
      const cand = [...lines.slice(0, i), p2.join(', '), ...lines.slice(i + 1)];
      if (same(cand.join('\n'))) {
        parts.splice(j, 1);
        lines = cand;
        changed = true;
      }
    }
  }
}
console.log(JSON.stringify(c.options));
for (const f of c.files || []) if (f.path !== 'package.json') console.log(`--- ${f.path}\n${f.code}`);
console.log(`--- ${c.filename}\n${lines.join('\n')}`);
