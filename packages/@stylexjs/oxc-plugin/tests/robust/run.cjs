#!/usr/bin/env node
'use strict';
// Robustness probes: inputs and host situations where Babel throws a catchable error and the
// compiler must never take the Node process down. Each probe runs in its own process.
//   node tests/robust/run.cjs [--json out.json] [--jobs N] [--filter re] [--pkg dir]
// --pkg runs the probes against another package checkout (to compare before and after a fix).
// Ids: `robust > <probe>`. Exit 1 when any probe fails, unless --report-only (the gate).
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');

const argv = process.argv.slice(2);
const flag = (n, d) => (argv.includes(n) ? argv[argv.indexOf(n) + 1] : d);
const pkg = path.resolve(flag('--pkg', path.join(__dirname, '../..')));
const jobs = Number(flag('--jobs', Math.max(2, Math.min(16, Math.floor(os.cpus().length / 8)))));
const filter = flag('--filter') ? new RegExp(flag('--filter')) : null;
const jsonOut = flag('--json');

const caught = (r) => r && (r.status === 'ok' || r.status === 'error');
const ok = (r) => r && r.status === 'ok';

const probes = [];
const SHAPES = [
  'array', 'paren', 'object', 'binary', 'rbinary', 'unary', 'member', 'call', 'if', 'block', 'jsx', 'arrow',
  'ternary', 'template', 'tstype', 'flowtype', 'flowrenders', 'createparen', 'createobj', 'createbinary',
  'createarray', 'createconst',
];
for (const n of [10_000, 100_000, 1_000_000]) {
  for (const where of ['main', 'worker']) {
    for (const shape of SHAPES) {
      if (shape === 'createconst' && n > 100_000) continue;
      probes.push({ id: `deep > ${shape} ${n / 1000}k ${where}`, args: ['deep', shape, n, where], check: caught });
    }
  }
}
for (const shape of ['array', 'paren', 'jsx', 'ternary', 'member', 'call']) {
  probes.push({ id: `deep > ${shape} 10k worker with a 1 MiB stack`, args: ['deep', shape, 10_000, 'smallworker'], check: caught });
}
probes.push(
  { id: 'workers > three in sequence', args: ['sequential'], check: ok },
  { id: 'workers > terminate mid-transform', args: ['terminate'], check: ok },
  { id: 'workers > terminate while a callback runs', args: ['terminate', 'callbacks'], check: ok },
  { id: 'workers > 8 workers agree with the main thread', args: ['pool8'], check: ok },
  { id: 'workers > callback throws in a worker', args: ['cbworker'], check: ok },
  // Panics in 8 workers at once, then on the main thread: errors only, nothing on stderr.
  { id: 'workers > 8 workers panicking print nothing', args: ['panicrace'], check: (r, p) => ok(r) && p.stderr.trim() === '' },
  { id: 'addon > two copies in one process', args: ['doubleload'], check: ok },
  { id: 'stack > env callback near the JS stack limit', args: ['edge', 'cb'], check: ok },
  { id: 'stack > transform near the JS stack limit', args: ['edge', 'nocb'], check: ok },
  { id: 'stack > env callback near the JS stack limit in a worker', args: ['edge', 'cb', 'worker'], check: ok },
  { id: 'stack > transform near the JS stack limit in a worker', args: ['edge', 'nocb', 'worker'], check: ok },
  { id: 'reenter > transformSync from a callback, same options', args: ['reenter', 'same'], check: ok },
  { id: 'reenter > transformSync from a callback, other options', args: ['reenter', 'other'], check: ok },
  { id: 'reenter > callbacks two transforms deep', args: ['reenter', 'nested'], check: ok },
);
// V8 refuses strings longer than 2^29 - 24 units: Babel's evaluation throws "Invalid string length".
const invalidLength = (r) => r && r.status === 'error' && /Invalid string length/.test(r.msg) && r.ms < 20_000;
for (const [kind, n] of [['double', 26], ['double', 40], ['template', 26], ['repeat', 30], ['pad', 30], ['join', 600_000]]) {
  probes.push({ id: `quota > ${kind} ${n}`, args: ['quota', kind, n], check: invalidLength });
}

function runProbe(p) {
  return new Promise((resolve) => {
    const t = Date.now();
    // No core dumps from the probes that crash.
    const cmd = [process.execPath, path.join(__dirname, 'probe.cjs'), ...p.args.map(String)];
    const child = spawn(process.platform === 'win32' ? cmd[0] : '/bin/sh', process.platform === 'win32' ? cmd.slice(1) : ['-c', 'ulimit -c 0; exec "$@"', 'sh', ...cmd], {
      env: { ...process.env, ROBUST_PKG: pkg, RUST_BACKTRACE: '0' },
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    let stdout = '';
    let stderr = '';
    child.stdout.on('data', (d) => { stdout += d; });
    child.stderr.on('data', (d) => { if (stderr.length < 1e5) stderr += d; });
    let timedOut = false;
    const timer = setTimeout(() => { timedOut = true; child.kill('SIGKILL'); }, 90_000);
    child.on('close', (code, signal) => {
      clearTimeout(timer);
      const line = stdout.split('\n').find((l) => l.startsWith('RESULT '));
      const result = line ? JSON.parse(line.slice(7)) : null;
      const outcome = timedOut ? 'timeout' : signal ? `crash:${signal}` : code !== 0 ? `exit:${code}` : result ? result.status : 'no-result';
      const proc = { code, signal, stderr };
      const pass = !timedOut && !signal && code === 0 && p.check(result, proc);
      resolve({ id: p.id, pass, outcome, result, ms: Date.now() - t, stderr: stderr.trim().split('\n').slice(-2).join(' | ').slice(0, 200) });
    });
  });
}

(async () => {
  const todo = probes.filter((p) => !filter || filter.test(p.id));
  const results = new Array(todo.length);
  let next = 0;
  await Promise.all(
    Array.from({ length: Math.min(jobs, todo.length) }, async () => {
      while (next < todo.length) {
        const i = next++;
        results[i] = await runProbe(todo[i]);
        const r = results[i];
        const detail = r.result && (r.result.msg || (r.result.outcomes && JSON.stringify(r.result.outcomes)) || '');
        console.log(`${r.pass ? 'ok  ' : 'FAIL'} ${r.id} => ${r.outcome}${detail ? ` (${detail})` : ''}${!r.pass && r.stderr ? ` [stderr] ${r.stderr}` : ''}`);
      }
    }),
  );
  const passed = results.filter((r) => r.pass);
  console.log(`\n${passed.length}/${results.length} robustness probes pass`);
  if (jsonOut) {
    fs.writeFileSync(jsonOut, JSON.stringify({ ok: passed.map((r) => `robust > ${r.id}`), total: results.length, results }, null, 1));
  }
  process.exitCode = passed.length === results.length || argv.includes('--report-only') ? 0 : 1;
})();
