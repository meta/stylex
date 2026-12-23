'use strict';

// Fuzz worker. A native crash kills only this process, and the parent respawns it.

const { setup } = require('./compare.cjs');

const cfg = JSON.parse(process.env.STYLEX_FUZZ_CFG);
process.chdir(cfg.root);
const engine = setup(cfg);

process.on('message', (msg) => {
  if (msg.type !== 'eval') return;
  let result;
  try {
    result = engine.evalSpec(msg.spec, { full: msg.full });
  } catch (e) {
    result = { primary: 'harness-error', kinds: ['harness-error'], error: String(e && e.stack) };
  }
  try {
    process.send({ id: msg.id, result });
  } catch {
    // Options with functions (custom module resolution) cannot cross IPC. Send them as text.
    process.send({ id: msg.id, result: JSON.parse(JSON.stringify(result, (_k, v) => (typeof v === 'function' ? `[function ${v.name || 'anonymous'}]` : v))) });
  }
});
process.send({ ready: true });
