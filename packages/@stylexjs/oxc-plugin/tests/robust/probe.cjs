'use strict';
// One robustness probe, run in its own process by run.cjs. Prints `RESULT <json>`.
//   node probe.cjs <case> [args...]
// ROBUST_PKG names the package to load (default: this package). Covers stress
// cases (deep nesting, workers, a callback near the JS stack limit, string quotas).
const path = require('node:path');
const fs = require('node:fs');
const os = require('node:os');
const { Worker, isMainThread, parentPort, workerData } = require('node:worker_threads');

const PKG = path.resolve(process.env.ROBUST_PKG || path.join(__dirname, '../..'));
const H = "import * as stylex from '@stylexjs/stylex';\n";
const RED = "export const s = stylex.create({a: {color: 'red'}});\n";
let oxs;
const load = () => (oxs ??= require(path.join(PKG, 'js/index.js')));
const compile = (code, opts = {}) => load().transformSync(code, { filename: '/app/src/a.js', ...opts });
const report = (r) => console.log('RESULT ' + JSON.stringify(r));
const msgOf = (e) => String(e && e.message !== undefined ? e.message : e).split('\n')[0].slice(0, 160);

// ---------------------------------------------------------------- deep nesting

function deepSource(shape, n) {
  const r = (s) => s.repeat(n);
  const head = H + RED;
  switch (shape) {
    case 'array': return { code: head + `const x = ${r('[')}0${r(']')};\n` };
    case 'paren': return { code: head + `const x = ${r('(')}0${r(')')};\n` };
    case 'object': return { code: head + `const x = ${r('{a:')}0${r('}')};\n` };
    case 'binary': return { code: head + `const x = 1${r('+1')};\n` };
    case 'rbinary': return { code: head + `const x = ${r('1+(')}1${r(')')};\n` };
    case 'unary': return { code: head + `const x = ${r('!')}0;\n` };
    case 'member': return { code: head + `const x = a${r('.b')};\n` };
    case 'call': return { code: head + `const x = f${r('()')};\n` };
    case 'if': return { code: head + `function f(a){ ${r('if (a) ')}return 1; }\n` };
    case 'block': return { code: head + `${r('{')}${r('}')}\n` };
    case 'jsx': return { code: head + `const x = ${r('<a>')}${r('</a>')};\n` };
    case 'arrow': return { code: head + `const x = ${r('()=>')}0;\n` };
    case 'ternary': return { code: head + `const x = ${r('a?')}0${r(':0')};\n` };
    case 'template': return { code: head + `const x = ${r('`${')}0${r('}`')};\n` };
    case 'tstype': return { code: head + `type T = ${r('A<')}B${r('>')};\n`, filename: '/app/src/a.ts' };
    case 'flowtype': return { code: '// @flow\n' + head + `type T = ${r('?')}B;\n` };
    case 'flowrenders': return { code: '// @flow\n' + head + `type T = ${r('renders ')}B;\n` };
    case 'createparen': return { code: H + `export const s = stylex.create({a: {color: ${r('(')}'red'${r(')')}}});\n` };
    case 'createobj': return { code: H + `export const s = stylex.create({a: {color: ${r('{default: ')}'red'${r('}')}}});\n` };
    case 'createbinary': return { code: H + `export const s = stylex.create({a: {width: 0${r('+1')}}});\n` };
    case 'createarray': return { code: H + `export const s = stylex.create({a: {width: ${r('[')}1${r(']')}${r('[0]')}}});\n` };
    case 'createconst': {
      let s = H + 'const c0 = 1;\n';
      for (let i = 1; i <= n; i++) s += `const c${i} = c${i - 1} + 1;\n`;
      return { code: s + `export const s = stylex.create({a: {width: c${n}}});\n` };
    }
    default: throw new Error('unknown shape ' + shape);
  }
}

function deepHere(shape, n) {
  const { code, filename } = deepSource(shape, n);
  const t = process.hrtime.bigint();
  try {
    const out = compile(code, filename ? { filename } : {});
    return { status: 'ok', ms: Number(process.hrtime.bigint() - t) / 1e6, len: out.code.length };
  } catch (e) {
    return { status: 'error', ms: Number(process.hrtime.bigint() - t) / 1e6, msg: msgOf(e) };
  }
}

// ---------------------------------------------------------------- workers

function files(n, salt) {
  const out = [];
  for (let i = 0; i < n; i++) {
    out.push(H + `export const s = stylex.create({a${i}: {color: 'red', marginTop: ${i + salt}, ':hover': {color: 'blue'}}, b: {width: ${i}}});\n` +
      `export const v = stylex.defineVars({c${i}: '${i}px'});\nexport const p = (x) => stylex.props(s.a${i}, x && s.b);\n`);
  }
  return out;
}
// Inputs that make the core panic or fail validation.
const BAD = [
  H + "export const s = stylex.create({a: {color: ''}});",
  H + "export const s = stylex.create({a: {color: 'red !important !important'}});",
  H + "export const s = stylex.create({a: {content: '\"abc'}});",
  H + "export const s = stylex.create({a: {width: 'calc(1px'}});",
  H + "export const s = stylex.create({a: {color: {default: 'red', ':hover': {':focus': {'@media x': 1}}}}});",
  H + "export const s = stylex.create({a: {':hover': {':hover': {color: 'red'}}}});",
  H + "export const s = stylex.keyframes({from: {color: 'red', ':hover': {}}});",
  H + "export const s = stylex.create({a: {color: stylex.firstThatWorks()}});",
  H + "export const v = stylex.defineVars({a: {default: 'x', '@media x': {'@media y': 'z'}}});",
  H + "export const s = stylex.create({a: {transition: 'all 1s', marginInline: '1px 2px 3px'}});",
];

// A transform (with an env callback, or without) started at every depth near the JS stack limit.
function edgeHere(kind) {
  const src = H + (kind === 'cb' ? "export const s = stylex.create({a: {color: stylex.env.f('x')}});" : RED);
  const opts = kind === 'cb' ? { env: { f: () => 'red' } } : {};
  compile(src, opts);
  const outcomes = {};
  for (let pass = 0; pass < 3; pass++) {
    const got = nearStackLimit(400, () => {
      try { compile(src, opts); return 'ok'; } catch (e) { return e instanceof RangeError ? 'RangeError' : 'Error:' + msgOf(e).slice(0, 40); }
    });
    for (const [k, v] of Object.entries(got)) outcomes[k] = (outcomes[k] || 0) + v;
  }
  return { status: 'ok', outcomes };
}

function workerJob({ job, args }) {
  if (job === 'deep') return deepHere(args[0], Number(args[1]));
  if (job === 'edge') return edgeHere(args[0]);
  if (job === 'one') return { ok: compile(H + RED).code.includes('x1e2nbdu') };
  if (job === 'pool') {
    const fs = files(150, 0);
    let codes;
    for (let rep = 0; rep < 4; rep++) {
      codes = fs.map((f, i) => compile(f, { filename: `/app/src/f${i}.stylex.js`, unstable_moduleResolution: { type: 'haste' } }).code);
    }
    return { codes };
  }
  if (job === 'bad') {
    let n = 0;
    for (let rep = 0; rep < 300; rep++) for (const b of BAD) { try { compile(b); } catch { n++; } }
    return { n };
  }
  if (job === 'loop') {
    const big = H + files(2000, 7).join('\n').replace(/^import.*$/gm, '');
    for (;;) compile(big);
  }
  if (job === 'loopcb') {
    // Thousands of env callbacks per file, so termination lands while one runs.
    let body = '';
    for (let i = 0; i < 2000; i++) body += `export const s${i} = stylex.create({a: {color: stylex.env.f('${i}'), width: stylex.env.g(${i})}});\n`;
    const opts = { env: { f: () => 'red', g: (n) => `${n}px` } };
    for (;;) compile(H + body, opts);
  }
  if (job === 'cb') {
    let first;
    try {
      compile(H + "export const s = stylex.create({a: {color: stylex.env.f('x')}});", { env: { f: () => { throw new Error('boom'); } } });
      first = 'no-throw';
    } catch (e) {
      first = msgOf(e);
    }
    return { ok: compile(H + RED).code.includes('x1e2nbdu'), first };
  }
  throw new Error('unknown job ' + job);
}

if (!isMainThread) {
  let msg;
  try {
    msg = workerJob(workerData);
  } catch (e) {
    msg = { error: msgOf(e) };
  }
  parentPort.postMessage(msg);
  return;
}

function runWorker(data, opts = {}) {
  return new Promise((resolve) => {
    const w = new Worker(__filename, { workerData: data, env: { ...process.env, ROBUST_PKG: PKG }, ...opts });
    let msg = null;
    w.on('message', (m) => { msg = m; });
    w.on('error', (e) => { msg = { error: msgOf(e) }; });
    w.on('exit', (code) => resolve({ msg, code }));
  });
}

// Recurses until the JS stack overflows, then runs `f` once in each of the `count` frames
// nearest the limit while unwinding. Returns how often each outcome came back.
function nearStackLimit(count, f) {
  const outcomes = {};
  let done = 0;
  (function r() {
    try { r(); } catch {}
    if (done >= count) return;
    done++;
    let o;
    try { o = f(); } catch { o = 'probe-overflow'; }
    outcomes[o] = (outcomes[o] || 0) + 1;
  })();
  return outcomes;
}

const cases = {
  async deep(shape, n, where = 'main') {
    if (where === 'main') return deepHere(shape, Number(n));
    const opts = where === 'smallworker' ? { resourceLimits: { stackSizeMb: 1 } } : {};
    const o = await runWorker({ job: 'deep', args: [shape, n] }, opts);
    return o.msg && !o.msg.error ? o.msg : { status: 'worker-error', msg: o.msg && o.msg.error, code: o.code };
  },
  // Three workers one after another, each loading the addon after the last one exited.
  async sequential() {
    const outs = [];
    for (let i = 0; i < 3; i++) outs.push(await runWorker({ job: 'one' }));
    const ok = outs.every((o) => o.msg && o.msg.ok);
    return { status: ok ? 'ok' : 'bad', outs: outs.map((o) => o.msg && (o.msg.ok ? 'ok' : o.msg.error)) };
  },
  // worker.terminate() while a transform runs.
  async terminate(kind = 'plain') {
    for (let i = 0; i < 10; i++) {
      const job = kind === 'callbacks' ? 'loopcb' : 'loop';
      const w = new Worker(__filename, { workerData: { job }, env: { ...process.env, ROBUST_PKG: PKG } });
      await new Promise((r) => setTimeout(r, 30 + i * 7));
      await w.terminate();
    }
    // The process still compiles afterwards.
    return { status: compile(H + RED).code.includes('x1e2nbdu') ? 'ok' : 'bad' };
  },
  // 8 workers compile the same files as the main thread.
  async pool8() {
    const fs = files(150, 0);
    const ref = fs.map((f, i) => compile(f, { filename: `/app/src/f${i}.stylex.js`, unstable_moduleResolution: { type: 'haste' } }).code);
    const outs = await Promise.all(Array.from({ length: 8 }, () => runWorker({ job: 'pool' })));
    let diffs = 0;
    const errs = [];
    for (const o of outs) {
      if (!o.msg || o.msg.error) { errs.push(o.msg && o.msg.error); continue; }
      o.msg.codes.forEach((c, i) => { if (c !== ref[i]) diffs++; });
    }
    return { status: diffs || errs.length ? 'bad' : 'ok', diffs, errs: errs.slice(0, 3) };
  },
  // 8 workers hit compiler panics at once, then the main thread does. run.cjs checks stderr.
  async panicrace() {
    const outs = await Promise.all(Array.from({ length: 8 }, () => runWorker({ job: 'bad' })));
    const main = BAD.map((b) => { try { compile(b); return 'ok'; } catch (e) { return msgOf(e).slice(0, 60); } });
    const bad = outs.filter((o) => !o.msg || o.msg.error || !(o.msg.n > 0)).length;
    return { status: bad ? 'bad' : 'ok', badWorkers: bad, main };
  },
  async cbworker() {
    const o = await runWorker({ job: 'cb' });
    return { status: o.msg && o.msg.ok ? 'ok' : 'bad', detail: o.msg };
  },
  // Two copies of the addon in one process.
  doubleload() {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'oxs-robust-'));
    try {
      const copy = path.join(tmp, 'copy.node');
      fs.copyFileSync(path.join(PKG, 'js/stylex_oxc.node'), copy);
      const a = compile(H + RED).code;
      const second = require(copy);
      const b = new second.Compiler('{}').transform(H + RED, '/app/src/a.js').code;
      return { status: a === b ? 'ok' : 'bad' };
    } catch (e) {
      return { status: 'error', msg: msgOf(e) };
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  },
  async edge(kind = 'cb', where = 'main') {
    if (where === 'main') return edgeHere(kind);
    const o = await runWorker({ job: 'edge', args: [kind] });
    return o.msg && !o.msg.error ? o.msg : { status: 'worker-error', msg: o.msg && o.msg.error, code: o.code };
  },
  // Strings past V8's length limit.
  quota(kind, nStr) {
    const n = Number(nStr);
    let s;
    if (kind === 'double') {
      s = H + "const a0 = 'xxxxxxxxxxxxxxxx';\n";
      for (let i = 1; i <= n; i++) s += `const a${i} = a${i - 1} + a${i - 1};\n`;
      s += `export const s = stylex.create({a: {content: a${n}}});\n`;
    } else if (kind === 'template') {
      s = H + "const a0 = 'xxxxxxxxxxxxxxxx';\n";
      for (let i = 1; i <= n; i++) s += `const a${i} = \`\${a${i - 1}}\${a${i - 1}}\`;\n`;
      s += `export const s = stylex.create({a: {content: a${n}}});\n`;
    } else if (kind === 'repeat') {
      s = H + `export const s = stylex.create({a: {content: 'x'.repeat(${2 ** n})}});\n`;
    } else if (kind === 'pad') {
      s = H + `export const s = stylex.create({a: {content: 'x'.padStart(${2 ** n})}});\n`;
    } else if (kind === 'join') {
      s = H + `const a = [${Array(64).fill("'xxxxxxxxxxxxxxxx'").join(',')}];\n` +
        `const b = Array.from({length: ${n}}, () => a.join('')).join('');\nexport const s = stylex.create({a: {content: b}});\n`;
    } else {
      throw new Error('unknown quota ' + kind);
    }
    const t = Date.now();
    let out;
    try {
      compile(s);
      out = { status: 'ok' };
    } catch (e) {
      out = { status: 'error', msg: msgOf(e), name: e && e.constructor && e.constructor.name };
    }
    out.ms = Date.now() - t;
    return out;
  },
  // transformSync from inside an env callback, with the same options and with other options.
  reenter(which = 'same') {
    const inner = H + "export const t = stylex.create({b: {color: 'blue'}});";
    const opts = { env: {} };
    let innerCode = null;
    // `nested`: the inner transform calls back into JS too, two levels deep.
    const nestedOpts = { env: { g: () => compile(inner, { dev: true }).code.length > 0 ? 'blue' : 'x' } };
    const innerSrc = which === 'nested' ? H + "export const t = stylex.create({b: {color: stylex.env.g()}});" : inner;
    opts.env.f = () => {
      innerCode = compile(innerSrc, which === 'same' ? opts : which === 'nested' ? nestedOpts : { dev: true }).code;
      return 'red';
    };
    try {
      const out = compile(H + "export const s = stylex.create({a: {color: stylex.env.f('x')}});", opts);
      const ok = out.code.includes('x1e2nbdu') && innerCode != null;
      return { status: ok ? 'ok' : 'bad', outer: out.code.includes('x1e2nbdu'), inner: innerCode != null };
    } catch (e) {
      return { status: 'error', msg: msgOf(e) };
    }
  },
};

(async () => {
  const [name, ...args] = process.argv.slice(2);
  if (!cases[name]) throw new Error('unknown case ' + name);
  report(await cases[name](...args));
})();
