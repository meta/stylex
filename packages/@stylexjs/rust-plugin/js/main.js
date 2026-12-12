'use strict';
// The API of @stylexjs/rust-plugin (js/index.js loads this file).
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
const { normalizeOptions, encodeValue, decodeValue, withStringFlags, encodeString: encodeLoneString, isPlainData, PREFIX } = require('./options.js');

const ADDON = process.env.OXS_ADDON || path.join(__dirname, 'stylex_oxc.node');
// Loaded with this module, as napi packages usually do: loading the native code (about 1 ms)
// is part of startup, not of the first file's transform.
const native = require(ADDON);
// Math functions and `**` fold with this Node's own Math (crate::builtins::host_math): their
// last digit depends on how Node was built. Every compiler gets a callback for these folds
// (`makeCallJs`). Built-ins this Node lacks (String.prototype.isWellFormed on Node 18,
// Math.f16round before Node 24) deopt, as Babel's evaluation does here.
native.checkBuiltins();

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

// callJs(id, argsJson) -> resultJson, the one callback Rust uses. It is left out when the
// options hold no functions and no host values.
//
// `id` indexes `fns`, which encodeValue fills while it encodes the options. HOST_OP asks about
// a host value instead: ["get", id, key], ["string", id], ["static", name, ...args] for an
// `Object` static, or ["math", name, ...args]. `argsJson` is a JSON array of bridge values
// (see encodeValue in options.js). The reply is one bridge value, or
// {__oxsStrings: value, lone, mapped} when its strings needed surrogate mapping, or
// {__oxsErr: message} when the call failed.
//
// A throw from a caller's function (env function, resolver, getCanonicalFilePath,
// debugFilePath) is kept here as thrown, and `run` throws that value when the transform
// returns, as Babel does. Rust only sees a marker. Once one has thrown, later callbacks in the
// same transform throw the marker without calling the caller's code, because Babel would have
// stopped at the first throw.
const NO_THROW = Symbol('no throw');
const errText = (e) => String(e && e.message !== undefined ? e.message : e);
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
      case 'strmethod':
        // Text whose result needs Unicode or ICU tables (crate::builtins::host_string_method).
        return [String.prototype[args[1]].apply(args[2], args.slice(3)), undefined];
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
      return JSON.stringify({ __oxsErr: errText(e) });
    }
    try {
      if (entry.op) [value, self] = entry.fn(args);
      else value = entry.fn.apply(entry.self, args);
    } catch (e) {
      if (entry.internal) return JSON.stringify({ __oxsErr: errText(e) });
      state.thrown = e;
      return '{"__oxsErr":"host callback threw"}';
    }
    try {
      const r = withStringFlags(() => encodeValue(value, fns, self));
      if (!r.lone && !r.mapped) return JSON.stringify(r.value);
      return JSON.stringify({ __oxsStrings: r.value, lone: r.lone, mapped: r.mapped });
    } catch (e) {
      return JSON.stringify({ __oxsErr: errText(e) });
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
const symbolIds = new Map();
let nextFnId = 0;
const idOf = (v) => {
  const ids = typeof v === 'symbol' ? symbolIds : fnIds;
  let id = ids.get(v);
  if (id === undefined) {
    // Symbols are WeakMap keys only from Node 20, so their Map is bounded. Ids are never reused:
    // a symbol seen again after a clear only keys a new compiler.
    if (ids === symbolIds && ids.size >= 1024) ids.clear();
    id = ++nextFnId;
    ids.set(v, id);
  }
  return id;
};
// Whether encodeValue sends `v` as data. Any other object (a Map, class instance, proxy, object
// with getters) crosses as a reference that the compiler reads live, so it counts by identity.
// Cached per object: options are usually the same objects for every file.
const plain = new WeakMap();
function isPlain(v) {
  let p = plain.get(v);
  if (p === undefined) {
    p = isPlainData(v);
    plain.set(v, p);
  }
  return p;
}
// A string that is equal for equal options. Functions, symbols and host objects count by
// identity.
function keyOf(v, seen) {
  switch (typeof v) {
    case 'string':
      return JSON.stringify(v);
    case 'number':
      // String(-0) is '0', but -0 crosses as its own value.
      return Object.is(v, -0) ? 'n-0' : `n${String(v)}`;
    case 'boolean':
    case 'bigint':
      return `${(typeof v)[0]}${String(v)}`;
    case 'undefined':
      return 'u';
    case 'function':
    case 'symbol':
      return `f${idOf(v)}`;
  }
  if (v === null) return 'n';
  if (v instanceof RegExp) return `r${String(v)}`;
  if (!isPlain(v)) return `o${idOf(v)}`;
  // A cycle crosses as a reference to the object it meets again (encodeValue): its identity.
  if (seen.has(v)) return `o${idOf(v)}`;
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
    compiler: new (native.Compiler)(JSON.stringify(nativeOptions)),
    errors,
    host,
    fns,
    // The functions and host objects the options hold. Callbacks add more while a transform
    // runs, and those are released when it ends (releaseTransient).
    ownFns: fns.length,
    depth: 0,
    callJs: makeCallJs(fns, host),
  };
}

function stripKeys(options) {
  const out = {};
  for (const k of Object.keys(options || {})) if (!SKIP_KEYS.has(k)) out[k] = options[k];
  return out;
}

// Babel reads the plugin options for every file, so an options object changed in place between
// files takes effect. Compilers are cached, so each cache hit is confirmed against a snapshot of
// the options' contents: a flat list of every key and leaf value, compared with Object.is in one walk.
// Functions compare by identity. This allocates nothing and costs well under a microsecond for
// usual options. Options with plain data nested deeper than SNAP_DEPTH (or a cycle) get no
// snapshot, and are keyed on every file instead.
const SNAP_DEPTH = 8;
const OPEN = Symbol('open');
const CLOSE = Symbol('close');

// False when `v` is too deep to snapshot.
function snapValue(v, out, depth) {
  if (v === null || typeof v !== 'object' || v instanceof RegExp || !isPlain(v)) {
    out.push(v);
    return true;
  }
  if (depth >= SNAP_DEPTH) return false;
  out.push(OPEN);
  if (Array.isArray(v)) {
    out.push(v.length);
    for (let i = 0; i < v.length; i++) if (!snapValue(v[i], out, depth + 1)) return false;
  } else {
    for (const k in v) {
      out.push(k);
      if (!snapValue(v[k], out, depth + 1)) return false;
    }
  }
  out.push(CLOSE);
  return true;
}

function snapshot(opts) {
  const out = [];
  for (const k in opts) {
    if (SKIP_KEYS.has(k)) continue;
    out.push(k);
    if (!snapValue(opts[k], out, 1)) return null;
  }
  return out;
}

// Walks `v` in snapshot order from index `i`. Returns the next index, or -1 on a difference.
function matchValue(v, snap, i) {
  if (v === null || typeof v !== 'object' || v instanceof RegExp || !isPlain(v)) {
    return Object.is(snap[i], v) ? i + 1 : -1;
  }
  if (snap[i] !== OPEN) return -1;
  i++;
  if (Array.isArray(v)) {
    if (snap[i] !== v.length) return -1;
    i++;
    for (let j = 0; j < v.length; j++) {
      i = matchValue(v[j], snap, i);
      if (i < 0) return -1;
    }
  } else {
    for (const k in v) {
      if (snap[i] !== k) return -1;
      i = matchValue(v[k], snap, i + 1);
      if (i < 0) return -1;
    }
  }
  return snap[i] === CLOSE ? i + 1 : -1;
}

// Options that differ only in a string `classNamePrefix` share one compiler, and the prefix
// goes with each transform (the compiler thread swaps it in). A string prefix is always valid,
// so the option diagnostics are the same. A prefix with surrogates is part of the key instead
// (options.js encodes lone ones).
// It runs for every file: a loop, since V8 compiles a regex to machine code on its second use.
function sharedPrefix(opts) {
  const prefix = opts.classNamePrefix;
  if (typeof prefix !== 'string') return undefined;
  for (let i = 0; i < prefix.length; i++) {
    const c = prefix.charCodeAt(i);
    if (c >= 0xd800 && c <= 0xdfff) return undefined;
  }
  return prefix;
}

// `matches` for a snapshot: true when `opts` has the same contents. With `shared`, the
// snapshot's string prefix may differ from another string prefix that can be shared.
function matches(snap, opts, shared) {
  let i = 0;
  for (const k in opts) {
    if (SKIP_KEYS.has(k)) continue;
    if (snap[i] !== k) return false;
    if (shared && k === 'classNamePrefix') {
      if (sharedPrefix(opts) === undefined) return false;
      i += 2;
      continue;
    }
    i = matchValue(opts[k], snap, i + 1);
    if (i < 0) return false;
  }
  return i === snap.length;
}

// The last few option sets seen. Callers that pass one options object for every file, or
// spread one per file (`{...base, filename}`), hit this without building a key. A few slots
// cover a tool that alternates between a handful of option sets (dev and prod builds, several
// plugins).
const RECENT_SLOTS = 4;
const recent = [];

function entryFor(options) {
  const opts = options || {};
  for (let i = 0; i < recent.length; i++) {
    const slot = recent[i];
    if (!matches(slot.snap, opts, slot.entry.shared)) continue;
    if (i > 0) {
      recent.splice(i, 1);
      recent.unshift(slot);
    }
    return slot.entry;
  }
  const shared = sharedPrefix(opts) !== undefined;
  // Shared keys skip the prefix and start with `p`; full keys start with `{`.
  const key = shared ? `p${cacheKey(opts, 'classNamePrefix')}` : cacheKey(opts);
  let entry = byKey.get(key);
  if (entry == null) {
    // Evict the oldest compiler. Maps iterate in insertion order.
    if (byKey.size >= MAX_COMPILERS) byKey.delete(byKey.keys().next().value);
    entry = build(opts);
    entry.shared = shared;
    byKey.set(key, entry);
  }
  const snap = snapshot(opts);
  if (snap !== null) {
    recent.unshift({ snap, entry });
    if (recent.length > RECENT_SLOTS) recent.pop();
  }
  return entry;
}

// The prefix to pass with a transform of `opts` with `entry`'s compiler.
function prefixFor(entry, opts) {
  return entry.shared ? opts.classNamePrefix : undefined;
}

// V8's limits surface as RangeError in Babel, so they do here too.
const RANGE_ERRORS = /^(Maximum call stack size exceeded|Invalid string length)/;
function toError(e) {
  const [message, loc] = String(e.message).split('\u0000');
  if (loc && loc.startsWith('parse:')) {
    // A syntax error in a file read for cross-file parsing, as Babel's parser throws it.
    const [line, column, index] = loc.slice(6).split(':').map(Number);
    const err = new SyntaxError(message);
    err.loc = { line, column, index };
    err.code = 'BABEL_PARSE_ERROR';
    return err;
  }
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
// set (stylex_css::utils::lone). Map them back to code units.
const MAPPED = /[\u{10F800}-\u{10FFFF}]/gu;
const unmapChar = (c) => String.fromCharCode(c.codePointAt(0) - 0x10f800 + 0xd800);
const unmap = (t) => (t == null ? t : t.replace(MAPPED, unmapChar));
function unmapLone(out) {
  out.code = unmap(out.code);
  out.map = unmap(out.map);
  out.rules = unmap(out.rules);
  out.warnings = out.warnings.map(unmap);
  if (out.editTexts != null) out.editTexts = out.editTexts.map(unmap);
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
// One split is fastest before the JIT warms up (a first call); on large rule sets its array of
// every field is garbage the collector promotes, so those are read field by field.
function unpackRules(text) {
  if (text.length > 1 << 20) return unpackLargeRules(text);
  const f = text.slice(1).split('\u0000');
  const out = new Array(f.length / 4);
  for (let i = 0, j = 0; i < f.length; i += 4, j++) {
    const rtl = f[i + 2];
    out[j] = [f[i], { ltr: f[i + 1], rtl: rtl === '\u0001' ? null : rtl }, +f[i + 3]];
  }
  return out;
}
function unpackLargeRules(text) {
  const out = [];
  const n = text.length;
  let p = 1;
  while (p < n) {
    let q = text.indexOf('\u0000', p);
    const className = text.slice(p, q);
    p = q + 1;
    q = text.indexOf('\u0000', p);
    const ltr = text.slice(p, q);
    p = q + 1;
    q = text.indexOf('\u0000', p);
    const rtl = q - p === 1 && text.charCodeAt(p) === 1 ? null : text.slice(p, q);
    p = q + 1;
    q = text.indexOf('\u0000', p);
    if (q < 0) q = n;
    out.push([className, { ltr, rtl }, +text.slice(p, q)]);
    p = q + 1;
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
  // Flow with `all`: compiled text can lose the leading @flow comment (an added import goes
  // above it) that makes Babel's flow plugin read `f<T>(x)` as type arguments.
  const flowAll = ts ? [] : [['module', ['jsx', ['flow', { all: true }]]]];
  for (const [sourceType, p] of [['module', plugins], ['script', plugins], ...flowAll, ['module', ['jsx', 'typescript']]]) {
    try {
      verifyParser.parse(text, { sourceType, plugins: p, errorRecovery: false });
      return;
    } catch (e) {
      first ??= e;
    }
  }
  // Flow runtime syntax (match, component, hook, ...) and annotated catch parameters need
  // hermes-parser: not checked here.
  if ((/\b(match|component|hook|renders|enum|declare)\b/.test(text) || /\bcatch\s*\([^)]*:/.test(text)) && !ts) return;
  throw new Error(`oxs output does not parse (OXS_VERIFY_OUTPUT): ${first.message}`);
}

// Transforms run in this process (js/index.js keeps a code cache that covers them).
let transforms = 0;

// Drops the references callbacks added during a transform, so a cached compiler does not keep
// every callback result alive. The options' own references stay.
function releaseTransient(entry) {
  const { fns, ownFns } = entry;
  if (fns.length <= ownFns) return;
  if (fns.refIds !== undefined) for (let id = ownFns; id < fns.length; id++) if (fns[id].obj !== undefined) fns.refIds.delete(fns[id].obj);
  fns.length = ownFns;
}

// `lineMap` (js/babel.js, a reprint): [printed line, printed column, original line, ...] for
// debug data lines (Opts::line_map).
function run(entry, prefix, code, filename, syntaxHint, inputSourceMap, prefixHostThrows = true, lineMap = undefined) {
  transforms++;
  let out;
  let failure = null;
  const host = entry.host;
  const saved = host.thrown;
  host.thrown = NO_THROW;
  entry.depth++;
  try {
    out = entry.compiler.transform(
      code,
      // @babel/core resolves the file name against the working directory before plugins see
      // it (`D:\app\src\a.js` for `D:/app/src/a.js` on Windows, absolute for a relative one).
      filename == null ? undefined : typeof filename === 'string' ? path.resolve(filename) : String(filename),
      entry.callJs,
      filename == null ? syntaxHint : undefined,
      inputMapText(inputSourceMap),
      prefix,
      lineMap,
      // Through js/babel.js, Babel parsed the text and raised its early errors already.
      !prefixHostThrows,
    );
  } catch (e) {
    failure = e;
  } finally {
    if (--entry.depth === 0) releaseTransient(entry);
  }
  const thrown = host.thrown;
  host.thrown = saved;
  if (thrown !== NO_THROW) {
    if (prefixHostThrows) babelRethrow(thrown, filename);
    throw new HostThrow(thrown);
  }
  if (failure !== null) throw toError(failure);
  if (out.lone) unmapLone(out);
  // js/babel.js applies the edits to Babel's AST and does not read the text.
  if (VERIFY_OUTPUT && out.code != null && out.code !== code && out.edits == null) verifyOutput(out.code, filename, syntaxHint);
  const mapText = out.map;
  const result = {
    code: out.code ?? code,
    map: null,
    metadata: { stylex: parseRules(out.rules, out.tagged) },
    warnings: out.warnings,
    // A copy: the compiler's list outlives this file.
    errors: entry.errors.slice(),
  };
  if (mapText != null) {
    let parsed;
    Object.defineProperty(result, 'map', {
      enumerable: true,
      configurable: true,
      get: () => (parsed === undefined ? (parsed = JSON.parse(mapText)) : parsed),
    });
  }
  // The edits as applied (js/babel.js): [start, end, reused count, (text offset, source offset,
  // length) per reused run, ...] in UTF-8 bytes, and each edit's text.
  if (out.edits != null) Object.defineProperty(result, 'edits', { value: { list: out.edits, texts: out.editTexts } });
  return result;
}

/**
 * transformSync(code, options) -> { code, map, metadata: { stylex }, warnings, errors }
 * Errors carry `loc` ({line, column}) and `endLoc` when the compiler has a span.
 * `errors` are Babel's option diagnostics (it logs them with console.error for every file).
 */
function transformSync(code, options = {}) {
  const get = (k) => options && options[k];
  return transformWith(options || {}, code, get('filename'), get('__parserPlugins'), get('inputSourceMap'), true);
}

// The `flow` mode Babel's parser plugins imply. `['flow', { all: true }]` parses every file as
// Flow, pragma or not. `typescript` without `flow` reads `f<T>(x)` in a .js file as a call, not
// as the comparisons Flow's detect mode sees without a pragma.
function flowModeOf(plugins) {
  if (!Array.isArray(plugins)) return null;
  if (plugins.some((p) => Array.isArray(p) && p[0] === 'flow' && p[1] != null && p[1].all === true)) return 'all';
  const names = plugins.map((p) => (Array.isArray(p) ? p[0] : p));
  return names.includes('typescript') && !names.includes('flow') ? 'none' : null;
}

// Babel parser plugin names -> a file name for oxc's dialect, for files without a name.
function syntaxHint(plugins) {
  return plugins.includes('typescript') ? 'input.tsx' : undefined;
}

/**
 * createCompiler(options) -> { transform(code, filename, parserPlugins?, inputSourceMap?), errors }.
 * Reuse it across files. `parserPlugins` are Babel's: `['flow', { all: true }]` turns on
 * `flow: 'all'`, and `typescript` (without `flow`) turns Flow off and picks the dialect of an
 * unnamed file.
 */
function createCompiler(options = {}) {
  return {
    // Babel's option diagnostics for the options as they are now.
    get errors() {
      return entryFor(options).errors.slice();
    },
    transform: (code, filename, plugins, inputSourceMap) => transformWith(options, code, filename, plugins, inputSourceMap, true),
  };
}

function transformWith(options, code, filename, plugins, inputSourceMap, prefixHostThrows, lineMap) {
  // Options are re-checked per file (cheap), so changes made in place take effect.
  // The parser plugins' Flow mode, unless the caller set `flow` itself.
  const mode = options.flow == null ? flowModeOf(plugins) : null;
  const opts = mode != null ? { ...options, flow: mode } : options;
  const e = entryFor(opts);
  const hint = plugins ? syntaxHint(plugins.map((p) => (Array.isArray(p) ? p[0] : p))) : undefined;
  return run(e, prefixFor(e, opts), code, filename, hint, inputSourceMap, prefixHostThrows, lineMap);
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
  const css = native.processStylexRules(text.value, config ?? null, text.lone);
  return text.lone ? unmap(css) : css;
}

module.exports = { transformSync, createCompiler, processStylexRules };
// For js/babel.js: createCompiler's transform, but a callback's throw comes out as a HostThrow.
Object.defineProperty(module.exports, 'transformInBabel', {
  value: (options, code, filename, plugins, inputSourceMap, lineMap) => transformWith(options, code, filename, plugins, inputSourceMap, false, lineMap),
});
Object.defineProperty(module.exports, 'HostThrow', { value: HostThrow });
Object.defineProperty(module.exports, 'transformCount', { value: () => transforms });
Object.defineProperty(module.exports, 'PREFIX', { value: PREFIX });
// For js/babel.js: Babel's option diagnostics for these options, logged before a file's error.
Object.defineProperty(module.exports, 'optionErrors', { value: (options) => entryFor(options).errors });
// The Babel plugin (babel.js). The harness uses it in place of its generic adapter, so the suite
// runs the same adapter users get. Lazy: babel.js requires this file.
Object.defineProperty(module.exports, 'babelPlugin', {
  enumerable: true,
  get: () => require('./babel.js'),
});
