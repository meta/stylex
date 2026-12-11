#!/usr/bin/env node
'use strict';
// Host values in options (a Map, a class instance) are read live by the compiler, so a cached
// compiler must not be reused for a different object with the same contents, and references a
// transform's callbacks add must not outlive it.
//   node --expose-gc js/test/host-refs.cjs     (from any directory)
const assert = require('node:assert');
const { transformSync } = require('../index.js');

const css = (src, options) =>
  transformSync(src, { filename: '/app/a.js', ...options })
    .metadata.stylex.map((r) => r[1].ltr)
    .join(' ');
const read = (expr) =>
  `import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({ a: { color: ${expr} } });\n`;

// Two Maps with the same keys and different values, as the only difference: the cache sees
// them as different options, through the recent-options fast path and through the cache key.
const env = (color) => ({ m: new Map([['color', color]]) });
assert.match(css(read("stylex.env.m.get('color')"), { env: env('red') }), /color:red/);
assert.match(css(read("stylex.env.m.get('color')"), { env: env('blue') }), /color:blue/);
for (let i = 0; i < 6; i++) css(read("stylex.env.m.get('color')"), { env: env('red'), unrelated: i });
assert.match(css(read("stylex.env.m.get('color')"), { env: env('blue'), unrelated: 0 }), /color:blue/);

// One Map object changed in place between files is read live, as Babel reads it.
const live = new Map([['color', 'red']]);
assert.match(css(read("stylex.env.m.get('color')"), { env: { m: live } }), /color:red/);
live.set('color', 'green');
assert.match(css(read("stylex.env.m.get('color')"), { env: { m: live } }), /color:green/);

// Objects an env callback returns are released when the transform ends.
if (typeof global.gc === 'function') {
  const made = [];
  const options = {
    env: {
      f: () => {
        const m = new Map([['color', 'red']]);
        made.push(new WeakRef(m));
        return m;
      },
    },
  };
  for (let i = 0; i < 20; i++) assert.match(css(read("stylex.env.f().get('color')"), options), /color:red/);
  global.gc();
  setImmediate(() => {
    global.gc();
    const alive = made.filter((w) => w.deref() !== undefined).length;
    assert.strictEqual(alive, 0, `${alive} of ${made.length} callback results are still referenced`);
    console.log('host refs: ok');
  });
} else {
  console.log('host refs: ok (run with --expose-gc to check releases)');
}
