'use strict';
// Node entry for @stylexjs/oxc-plugin.
//
//   transformSync(code, options) -> { code, map, metadata: { stylex }, warnings, errors }
//   createCompiler(options)      -> { transform(code, filename), errors }   (batch-friendly)
//   processStylexRules(rules, config) -> css
//   babelPlugin                  -> the Babel plugin (babel.js)
//
// `options` are the Babel plugin options plus `filename`. Options are validated once per
// distinct options value (Babel's messages and fall-back defaults, see options.js) and turned
// into one native Compiler, so a build pays the option cost once, not per file.
const path = require('node:path');
const { normalizeOptions, encodeValue, decodeValue, withStringFlags, encodeString: encodeLoneString } = require('./options.js');

const ADDON = process.env.OXS_ADDON || path.join(__dirname, 'stylex_oxc.node');
// Loaded with this module, as napi packages usually do: loading the native code (about 1 ms)
// is part of startup, not of the first file's transform.
const native = require(ADDON);
function addon() {
  return native;
}
// Folding computes as this Node does (crates/stylex_oxc/src/pow, builtins.rs). `**` uses the
// port of the `pow` this Node runs, or asks this Node where no port is exact: a `pow` none of
// the known ones, and Windows, where node.exe links its own C runtime. Math functions use V8's
// fdlibm ports unless this Node was built with fused multiply-adds (macOS arm64), and then ask
// this Node too. Built-ins this Node lacks (String.prototype.isWellFormed on Node 18,
// Math.f16round before Node 24) deopt, as Babel's evaluation does here.
let HOST_FOLDS = false;
{
  // OXS_FOLD_WITH_NODE=1 asks Node for every fold it can (tests use it to run the Windows and
  // macOS paths anywhere).
  const force = process.env.OXS_FOLD_WITH_NODE === '1';
  const p = native.powProbes();
  const results = [];
  for (let i = 0; i < p.length; i += 2) results.push(Math.pow(p[i], p[i + 1]));
  const variant = native.setPowResults(results);
  // 2: none of the known pows; 3: the C library's (Node 24's --use-std-math-pow).
  const powViaHost = force || variant === 2 || (variant === 3 && process.platform === 'win32');
  native.setPowViaHost(powViaHost);
  const m = native.mathProbes();
  const mathResults = [];
  for (let i = 0; i < m.length; i += 3) mathResults.push(Math[m[i]](m[i + 1], m[i + 2]));
  const mathViaHost = force || !native.mathResultsMatch(mathResults);
  native.setMathViaHost(mathViaHost);
  HOST_FOLDS = powViaHost || mathViaHost;
  const missing = native.builtinNames().filter((name) => {
    let v = globalThis;
    for (const part of name.split('.')) v = v == null ? undefined : v[part];
    return typeof v !== 'function';
  });
  native.setMissingBuiltins(missing);
}

// Code frames in errors are colored by @babel/code-frame's rule: picocolors' check, made once
// when the module loads (NO_COLOR or --no-color turn it off; FORCE_COLOR, --color, Windows, a
// TTY stdout or CI turn it on), unless FORCE_COLOR is "0" or "false" when the frame is made.
const PICOCOLORS_SUPPORTED = (() => {
  const p = process || {};
  const argv = p.argv || [];
  const env = p.env || {};
  return (
    !(!!env.NO_COLOR || argv.includes('--no-color')) &&
    (!!env.FORCE_COLOR || argv.includes('--color') || p.platform === 'win32' || ((p.stdout || {}).isTTY && env.TERM !== 'dumb') || !!env.CI)
  );
})();
let codeFrameColors = null;
function syncCodeFrameColors() {
  const force = process.env.FORCE_COLOR;
  const on = force === '0' || force === 'false' ? false : PICOCOLORS_SUPPORTED;
  if (on !== codeFrameColors) {
    codeFrameColors = on;
    native.setCodeFrameColors(on);
  }
}

// Keys the harness adds to the plugin options. Real callers never pass them.
const HARNESS_KEYS = ['__sourceType', '__parserPlugins', '__harness'];
// Per-file data never keys a compiler.
const SKIP_KEYS = new Set([...HARNESS_KEYS, 'filename', 'inputSourceMap']);

// ---------------------------------------------------------------- JS callbacks

// Babel resolves commonJS imports with `moduleResolve` from @dual-bundle/import-meta-resolve.
// Native resolution cannot see a Jest mock of that module, so when it is mocked the commonJS
// resolver runs here, with Babel's algorithm. Outside Jest this costs nothing.
function mockedModuleResolve() {
  if (typeof jest === 'undefined') return null;
  for (const from of [__dirname, process.cwd()]) {
    try {
      const mod = require(require.resolve('@dual-bundle/import-meta-resolve', { paths: [from] }));
      if (mod && mod.moduleResolve && mod.moduleResolve._isMockFunction === true) return mod;
      return null;
    } catch {}
  }
  return null;
}

// callJs(id, argsJson) -> resultJson, the one callback Rust uses (INTERFACES.md).
//
// A throw from a caller's function (env function, resolver, getCanonicalFilePath,
// debugFilePath) is kept here as thrown, and `run` throws that value when the transform
// returns, as Babel does. Rust only sees a marker. Once one has thrown, later callbacks in the
// same transform throw the marker without calling the caller's code, because Babel would have
// stopped at the first throw.
const NO_THROW = Symbol('no throw');
// The callJs id of a request on a host value (crate::eval::HOST_OP).
const HOST_OP = 0xffffffff;
function makeCallJs(fns, state) {
  // A function from the compiled file, passed to a callback. Calling it runs it on the waiting
  // compiler thread, as Babel's evaluated functions run. A callback it calls that throws throws
  // through it as thrown.
  // One function per closure, so the same closure passed twice is the same function.
  const made = new Map();
  const closure = ([owner, idx]) => {
    const key = `${owner}:${idx}`;
    let fn = made.get(key);
    if (fn === undefined) {
      if (made.size >= 4096) made.clear();
      fn = runClosure(owner, idx);
      made.set(key, fn);
    }
    return fn;
  };
  const runClosure = (owner, idx) => (...a) => {
    const before = state.thrown;
    let reply;
    try {
      reply = native.callClosure(owner, idx, JSON.stringify(encodeValue(a, fns)), callJs);
    } catch (e) {
      if (state.thrown !== before) {
        const thrown = state.thrown;
        state.thrown = before;
        throw thrown;
      }
      throw e;
    }
    return decodeValue(JSON.parse(reply), refs);
  };
  const target = (id) => (fns[id] ? (fns[id].fn !== undefined ? fns[id].fn : fns[id].obj) : undefined);
  const refs = { closure, fn: target, obj: target };
  // A request on a host value (crate::eval::host_op): [result, the object a function read off
  // it is called on]. A throw goes out as the callback's.
  const hostOp = (args) => {
    switch (args[0]) {
      case 'get': {
        const t = target(args[1]);
        return [t[args[2]], t];
      }
      case 'string':
        return [String(target(args[1])), undefined];
      case 'static':
        return [Object[args[2]](...args.slice(3)), undefined];
      case 'math':
        return [Math[args[1]](...args.slice(2)), undefined];
    }
    throw new Error(`unknown host request ${args[0]}`);
  };
  const callJs = (id, argsJson) => {
    if (state.thrown !== NO_THROW) return '{"__oxsErr":"host callback threw"}';
    const entry = id === HOST_OP ? { fn: hostOp, self: undefined, op: true } : fns[id];
    let args;
    let value;
    let self;
    try {
      args = decodeValue(JSON.parse(argsJson), refs);
    } catch (e) {
      return JSON.stringify({ __oxsErr: String(e && e.message !== undefined ? e.message : e) });
    }
    try {
      if (entry.op) [value, self] = entry.fn(args);
      else value = entry.fn.apply(entry.self, args);
    } catch (e) {
      if (entry.internal) return JSON.stringify({ __oxsErr: String(e && e.message !== undefined ? e.message : e) });
      state.thrown = e;
      return '{"__oxsErr":"host callback threw"}';
    }
    try {
      const r = withStringFlags(() => encodeValue(value, fns, self));
      if (!r.lone && !r.mapped) return JSON.stringify(r.value);
      return JSON.stringify({ __oxsStrings: r.value, lone: r.lone, mapped: r.mapped });
    } catch (e) {
      return JSON.stringify({ __oxsErr: String(e && e.message !== undefined ? e.message : e) });
    }
  };
  return callJs;
}

// Carries a callback's thrown value out to js/babel.js.
class HostThrow {
  constructor(value) {
    this.value = value;
  }
}

// What @babel/core does with an error thrown during a transform, in strict mode like Babel:
// prefix the message with the file name and set a code. A thrown string or null then fails
// with Babel's TypeError.
function babelRethrow(e, filename) {
  e.message = `${filename != null ? path.resolve(String(filename)) : 'unknown file'}: ${e.message}`;
  if (!e.code) e.code = 'BABEL_TRANSFORM_ERROR';
  throw e;
}

// ---------------------------------------------------------------- compilers

const fnIds = new WeakMap();
let nextFnId = 0;
// A string that is equal for equal options. Functions count by identity.
function keyOf(v, seen) {
  switch (typeof v) {
    case 'string':
      return JSON.stringify(v);
    case 'number':
    case 'boolean':
    case 'bigint':
      return `${(typeof v)[0]}${String(v)}`;
    case 'undefined':
      return 'u';
    case 'function':
      if (!fnIds.has(v)) fnIds.set(v, ++nextFnId);
      return `f${fnIds.get(v)}`;
    case 'symbol':
      return 's';
  }
  if (v === null) return 'n';
  if (v instanceof RegExp) return `r${String(v)}`;
  if (seen.has(v)) return 'c';
  seen.add(v);
  let out;
  if (Array.isArray(v)) {
    out = '[';
    for (const x of v) out += `${keyOf(x, seen)},`;
    out += ']';
  } else {
    out = '{';
    for (const k of Object.keys(v)) out += `${JSON.stringify(k)}:${keyOf(v[k], seen)},`;
    out += '}';
  }
  seen.delete(v);
  return out;
}

function cacheKey(options, skip) {
  let out = '{';
  for (const k of Object.keys(options)) {
    if (SKIP_KEYS.has(k) || k === skip) continue;
    out += `${JSON.stringify(k)}:${keyOf(options[k], new Set())},`;
  }
  return `${out}}`;
}

const byKey = new Map();
const byObject = new WeakMap();
const MAX_COMPILERS = 256;

function build(options) {
  const { native: nativeOptions, errors, fns, aliases } = normalizeOptions(stripKeys(options));
  const mr = nativeOptions.unstable_moduleResolution;
  if (mr != null && (mr.type === 'commonJS' || mr.type === 'experimental_crossFileParsing')) {
    const mod = mockedModuleResolve();
    if (mod != null) {
      const resolver = require('./resolve.js').commonJSResolver(mod, mr.rootDir);
      fns.push({ fn: (importPath, sourceFilePath) => resolver(importPath, sourceFilePath, aliases), self: undefined, internal: true });
      mr.filePathResolver = { __oxsFn: fns.length - 1 };
    }
  }
  const host = { thrown: NO_THROW };
  return {
    compiler: new (addon().Compiler)(JSON.stringify(nativeOptions)),
    errors,
    host,
    fns,
    callJs: fns.length > 0 || HOST_FOLDS ? makeCallJs(fns, host) : undefined,
  };
}

function stripKeys(options) {
  const out = {};
  for (const k of Object.keys(options || {})) if (!SKIP_KEYS.has(k)) out[k] = options[k];
  return out;
}

// Babel reads the plugin options for every file, so an options object changed in place between
// files takes effect. Compilers are cached, so each cache hit is confirmed against a snapshot of
// the options' contents: a flat list of every key and leaf value, compared with === in one walk.
// Functions compare by identity. This allocates nothing and costs well under a microsecond for
// usual options. Deeper than SNAP_DEPTH, a value compares by identity.
const SNAP_DEPTH = 8;
const OPEN = Symbol('open');
const CLOSE = Symbol('close');

function snapValue(v, out, depth) {
  if (v === null || typeof v !== 'object' || depth >= SNAP_DEPTH || v instanceof RegExp) {
    out.push(v);
    return;
  }
  out.push(OPEN);
  if (Array.isArray(v)) {
    out.push(v.length);
    for (let i = 0; i < v.length; i++) snapValue(v[i], out, depth + 1);
  } else {
    for (const k in v) {
      out.push(k);
      snapValue(v[k], out, depth + 1);
    }
  }
  out.push(CLOSE);
}

function snapshot(opts) {
  const out = [];
  for (const k in opts) {
    if (SKIP_KEYS.has(k)) continue;
    out.push(k);
    snapValue(opts[k], out, 1);
  }
  return out;
}

// Walks `v` in snapshot order from index `i`. Returns the next index, or -1 on a difference.
function matchValue(v, snap, i, depth) {
  if (v === null || typeof v !== 'object' || depth >= SNAP_DEPTH || v instanceof RegExp) {
    return snap[i] === v ? i + 1 : -1;
  }
  if (snap[i] !== OPEN) return -1;
  i++;
  if (Array.isArray(v)) {
    if (snap[i] !== v.length) return -1;
    i++;
    for (let j = 0; j < v.length; j++) {
      i = matchValue(v[j], snap, i, depth + 1);
      if (i < 0) return -1;
    }
  } else {
    for (const k in v) {
      if (snap[i] !== k) return -1;
      i = matchValue(v[k], snap, i + 1, depth + 1);
      if (i < 0) return -1;
    }
  }
  return snap[i] === CLOSE ? i + 1 : -1;
}

function matches(snap, opts) {
  let i = 0;
  for (const k in opts) {
    if (SKIP_KEYS.has(k)) continue;
    if (snap[i] !== k) return false;
    i = matchValue(opts[k], snap, i + 1, 1);
    if (i < 0) return false;
  }
  return i === snap.length;
}

// The last few option sets seen. Callers that spread one base options object per file
// (`{...base, filename}`) hit this without building a key. A few slots cover a tool that
// alternates between a handful of option sets (dev and prod builds, several plugins).
const RECENT_SLOTS = 4;
const recent = [];
function recentEntry(opts) {
  for (let i = 0; i < recent.length; i++) {
    const slot = recent[i];
    if (matches(slot.snap, opts)) {
      if (i > 0) {
        recent.splice(i, 1);
        recent.unshift(slot);
      }
      return slot.entry;
    }
  }
  return null;
}
function remember(snap, entry) {
  recent.unshift({ snap, entry });
  if (recent.length > RECENT_SLOTS) recent.pop();
}

function entryFor(options) {
  const opts = options || {};
  const own = byObject.get(opts);
  if (own != null && matches(own.snap, opts)) return own.entry;
  let entry = recentEntry(opts);
  let snap = null;
  if (entry == null) {
    entry = keyed(opts);
    snap = snapshot(opts);
    remember(snap, entry);
  }
  // Reuse by identity only for objects without per-file data, after a fresh check above.
  if (opts.filename === undefined && opts.__parserPlugins === undefined) {
    byObject.set(opts, { snap: snap ?? snapshot(opts), entry });
  }
  return entry;
}

// Options that differ only in a string `classNamePrefix` share one compiler: the entry for a
// new prefix reuses the validated options and native compiler, and passes the prefix with each
// transform (the compiler thread swaps it in). A string prefix is always valid, so the option
// diagnostics are the same. A prefix with surrogates takes the full path (options.js encodes
// lone ones).
const byBase = new Map();
const SURROGATE = /[\uD800-\uDFFF]/;

function keyed(opts) {
  const prefix = opts.classNamePrefix;
  const shared = typeof prefix === 'string' && !SURROGATE.test(prefix);
  const baseKey = shared ? cacheKey(opts, 'classNamePrefix') : null;
  // Shared keys end in the prefix's JSON string; full keys end in `}`.
  const key = shared ? baseKey + JSON.stringify(prefix) : cacheKey(opts);
  let entry = byKey.get(key);
  if (entry == null) {
    // Evict the oldest compiler. Maps iterate in insertion order.
    if (byKey.size >= MAX_COMPILERS) byKey.delete(byKey.keys().next().value);
    const base = shared ? byBase.get(baseKey) : undefined;
    if (base != null) {
      const host = { thrown: NO_THROW };
      entry = {
        compiler: base.compiler,
        prefix,
        errors: base.errors,
        host,
        fns: base.fns,
        callJs: base.fns.length > 0 || HOST_FOLDS ? makeCallJs(base.fns, host) : undefined,
      };
    } else {
      entry = build(opts);
      if (shared) {
        if (byBase.size >= MAX_COMPILERS) byBase.delete(byBase.keys().next().value);
        byBase.set(baseKey, entry);
      }
    }
    byKey.set(key, entry);
  }
  return entry;
}

// V8's limits surface as RangeError in Babel, so they do here too.
const RANGE_ERRORS = /^(Maximum call stack size exceeded|Invalid string length)/;
function toError(e) {
  const [message, loc] = String(e.message).split('\u0000');
  const err = RANGE_ERRORS.test(message) ? new RangeError(message) : new Error(message);
  if (loc) {
    const [l1, c1, l2, c2] = loc.split(':').map(Number);
    err.loc = { line: l1, column: c1 };
    err.endLoc = { line: l2, column: c2 };
  }
  return err;
}

// `inputSourceMap`: a map object or JSON text to compose with, or `true` to read the file's own
// sourceMappingURL comment (emit). Passed per file as text.
function inputMapText(m) {
  if (m == null || m === false) return undefined;
  if (m === true) return 'true';
  return typeof m === 'string' ? m : JSON.stringify(m);
}

// Strings from the compiler hold lone surrogates as U+10F800 + (unit - 0xD800) when `lone` is
// set (stylex_utils::lone). Map them back to code units.
const MAPPED = /[\u{10F800}-\u{10FFFF}]/gu;
const unmapChar = (c) => String.fromCharCode(c.codePointAt(0) - 0x10f800 + 0xd800);
const unmap = (t) => (t == null ? t : t.replace(MAPPED, unmapChar));
function unmapLone(out) {
  out.code = unmap(out.code);
  out.map = unmap(out.map);
  out.rules = unmap(out.rules);
  out.warnings = out.warnings.map(unmap);
}

// Non-finite numbers in defineConsts values arrive tagged (host.rs const_val_json).
const NON_FINITE = { NaN: Number.NaN, Infinity: Number.POSITIVE_INFINITY, '-Infinity': Number.NEGATIVE_INFINITY };
function untag(_key, v) {
  if (v !== null && typeof v === 'object' && !Array.isArray(v)) {
    const keys = Object.keys(v);
    if (keys.length === 1 && keys[0] === '__oxs' && Object.hasOwn(NON_FINITE, v.__oxs)) return NON_FINITE[v.__oxs];
  }
  return v;
}
// The packed form (host.rs rules_packed): \u0002, then class \0 ltr \0 rtl \0 priority per
// rule, joined by \0, with \u0001 for a null rtl. Splitting is about 3x faster than JSON.parse.
function unpackRules(text) {
  const f = text.slice(1).split('\u0000');
  const out = new Array(f.length / 4);
  for (let i = 0, j = 0; i < f.length; i += 4, j++) {
    const rtl = f[i + 2];
    out[j] = [f[i], { ltr: f[i + 1], rtl: rtl === '\u0001' ? null : rtl }, +f[i + 3]];
  }
  return out;
}
function parseRules(text, tagged) {
  if (text === '[]') return [];
  if (text.charCodeAt(0) === 2) return unpackRules(text);
  return tagged ? JSON.parse(text, untag) : JSON.parse(text);
}

// `prefixHostThrows`: a value thrown by a caller's callback gets Babel's file name prefix
// (transformSync and createCompiler). js/babel.js runs inside Babel, which adds it itself.
// Test-only: OXS_VERIFY_OUTPUT=1 reparses every changed output with @babel/parser and throws if
// it does not parse, so a fuzzer or test sees bad output as an error.
const VERIFY_OUTPUT = process.env.OXS_VERIFY_OUTPUT === '1';
let verifyParser;
function verifyOutput(text, filename, syntaxHint) {
  verifyParser ??= require('@babel/parser');
  const name = String(filename ?? syntaxHint ?? '');
  const ts = /\.[cm]?tsx?$/.test(name);
  const plugins = ts ? (name.endsWith('x') ? ['jsx', 'typescript'] : ['typescript']) : ['jsx', 'flow'];
  let first;
  for (const [sourceType, p] of [['module', plugins], ['script', plugins], ['module', ['jsx', 'typescript']]]) {
    try {
      verifyParser.parse(text, { sourceType, plugins: p, errorRecovery: false });
      return;
    } catch (e) {
      first ??= e;
    }
  }
  // Flow runtime syntax (match, component, hook, ...) needs hermes-parser: not checked here.
  if (/\b(match|component|hook|renders|enum|declare)\b/.test(text) && !ts) return;
  throw new Error(`oxs output does not parse (OXS_VERIFY_OUTPUT): ${first.message}`);
}

function run(entry, code, filename, syntaxHint, inputSourceMap, prefixHostThrows = true) {
  let out;
  let failure = null;
  const host = entry.host;
  const saved = host.thrown;
  host.thrown = NO_THROW;
  syncCodeFrameColors();
  try {
    out = entry.compiler.transform(
      code,
      // @babel/core resolves the file name against the working directory before plugins see
      // it (`D:\app\src\a.js` for `D:/app/src/a.js` on Windows, absolute for a relative one).
      filename == null ? undefined : typeof filename === 'string' ? path.resolve(filename) : String(filename),
      entry.callJs,
      filename == null ? syntaxHint : undefined,
      inputMapText(inputSourceMap),
      entry.prefix,
    );
  } catch (e) {
    failure = e;
  }
  const thrown = host.thrown;
  host.thrown = saved;
  if (thrown !== NO_THROW) {
    if (prefixHostThrows) babelRethrow(thrown, filename);
    throw new HostThrow(thrown);
  }
  if (failure !== null) throw toError(failure);
  if (out.lone) unmapLone(out);
  if (VERIFY_OUTPUT && out.code != null && out.code !== code) verifyOutput(out.code, filename, syntaxHint);
  const mapText = out.map;
  const result = {
    code: out.code ?? code,
    map: null,
    metadata: { stylex: parseRules(out.rules, out.tagged) },
    warnings: out.warnings,
    errors: entry.errors,
  };
  if (mapText != null) {
    let parsed;
    Object.defineProperty(result, 'map', {
      enumerable: true,
      configurable: true,
      get: () => (parsed === undefined ? (parsed = JSON.parse(mapText)) : parsed),
    });
  }
  // UTF-8 byte ranges [start, end, ...] of text that replaced a source span (js/babel.js).
  if (out.generated != null) Object.defineProperty(result, 'generated', { value: out.generated });
  return result;
}

function parserPlugins(options) {
  return ((options && options.__parserPlugins) || []).map((p) => (Array.isArray(p) ? p[0] : p));
}

/**
 * transformSync(code, options) -> { code, map, metadata: { stylex }, warnings, errors }
 * Errors carry `loc` ({line, column}) and `endLoc` when the compiler has a span.
 * `errors` are Babel's option diagnostics (it logs them with console.error for every file).
 */
function transformSync(code, options = {}) {
  return run(
    entryFor(withParserPlugins(options, options && options.__parserPlugins)),
    code,
    options && options.filename,
    syntaxHint(parserPlugins(options)),
    options && options.inputSourceMap,
  );
}

// Babel's `['flow', { all: true }]` parser plugin parses every file as Flow, pragma or not.
function flowAll(plugins) {
  if (!Array.isArray(plugins)) return false;
  return plugins.some((p) => Array.isArray(p) && p[0] === 'flow' && p[1] != null && p[1].all === true);
}

// The compiler options for a file parsed with these Babel parser plugins: `flow: 'all'` when
// the parser does, unless the caller set `flow` itself.
function withParserPlugins(options, plugins) {
  return options != null && options.flow == null && flowAll(plugins) ? { ...options, flow: 'all' } : options;
}

// Babel parser plugin names -> a file name for oxc's dialect, for files without a name.
function syntaxHint(plugins) {
  return plugins.includes('typescript') ? 'input.tsx' : undefined;
}

/**
 * createCompiler(options) -> { transform(code, filename, parserPlugins?, inputSourceMap?), errors }.
 * Reuse it across files. `parserPlugins` are Babel's: `['flow', { all: true }]` turns on
 * `flow: 'all'`, and `typescript` picks the dialect of an unnamed file.
 */
function createCompiler(options = {}) {
  return {
    // Babel's option diagnostics for the options as they are now.
    get errors() {
      return entryFor(options).errors;
    },
    transform: (code, filename, plugins, inputSourceMap) => transformWith(options, code, filename, plugins, inputSourceMap, true),
  };
}

function transformWith(options, code, filename, plugins, inputSourceMap, prefixHostThrows) {
  // Options are re-checked per file (cheap), so changes made in place take effect.
  const e = options.flow == null && flowAll(plugins) ? entryFor(withParserPlugins(options, plugins)) : entryFor(options);
  const hint = plugins ? syntaxHint(plugins.map((p) => (Array.isArray(p) ? p[0] : p))) : undefined;
  return run(e, code, filename, hint, inputSourceMap, prefixHostThrows);
}

/** processStylexRules(rules, config) -> css. Same contract as the Babel plugin's. */
function processStylexRules(rules, config = {}) {
  const normalized = Array.from(rules, (rule) => {
    const priority = Number(rule[2]);
    const fields = rule[1];
    const constVal = fields?.constVal;
    return [
      rule[0],
      typeof constVal === 'number' && !Number.isFinite(constVal) ? { ...fields, constVal: String(constVal) } : fields,
      Number.isFinite(priority) ? priority : String(priority),
    ];
  });
  const text = withStringFlags(() => JSON.stringify(normalized, (_k, v) => (typeof v === 'string' ? encodeLoneString(v) : v)));
  const css = addon().processStylexRules(text.value, config ?? null, text.lone);
  return text.lone ? unmap(css) : css;
}

module.exports = { transformSync, createCompiler, processStylexRules };
// For js/babel.js: createCompiler's transform, but a callback's throw comes out as a HostThrow.
Object.defineProperty(module.exports, 'transformInBabel', {
  value: (options, code, filename, plugins, inputSourceMap) => transformWith(options, code, filename, plugins, inputSourceMap, false),
});
Object.defineProperty(module.exports, 'HostThrow', { value: HostThrow });
// The Babel plugin (babel.js). The harness uses it in place of its generic adapter, so the suite
// runs the same adapter users get. Lazy: babel.js requires this file.
Object.defineProperty(module.exports, 'babelPlugin', {
  enumerable: true,
  get: () => require('./babel.js'),
});
