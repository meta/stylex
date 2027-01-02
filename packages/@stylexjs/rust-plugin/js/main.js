'use strict';
// The API of @stylexjs/rust-plugin (js/index.js loads this file).
//
//   transformSync(code, options) -> { code, map, metadata: { stylex }, warnings, errors }
//   createCompiler(options)      -> { transform(code, filename), errors }   (batch-friendly)
//   processStylexRules(rules, config) -> css
//   babelPlugin                  -> the Babel plugin (babel.js)
//
// `options` are the Babel plugin options plus `filename`. Each distinct value makes one Compiler.
const path = require('node:path');
const { normalizeOptions, encodeValue, decodeValue, withStringFlags, encodeString: encodeLoneString, isPlainData, PREFIX } = require('./options.js');

// Loaded with the module, so loading native code (about 1 ms) is not part of the first transform.
const native = require('./binding.js');
// Math folds use this Node's own Math, since the last digit depends on the Node build.
native.checkBuiltins();

// Per-file data never keys a compiler. Test harnesses pass `__parserPlugins` to transformSync.
const SKIP_KEYS = new Set(['__parserPlugins', 'filename', 'inputSourceMap']);

// Babel's commonJS `moduleResolve` may be a Jest mock native code cannot see. Then resolve here.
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

// callJs(id, argsJson) -> resultJson, the one Rust callback. `id` indexes `fns`, or is HOST_OP.
// A caller's throw is rethrown by `run` after the transform. Later callbacks skip caller code.
const NO_THROW = Symbol('no throw');
const errText = (e) => String(e && e.message !== undefined ? e.message : e);
// The callJs id of a request on a host value (crate::eval::HOST_OP).
const HOST_OP = 0xffffffff;
function makeCallJs(fns, state) {
  // Both callback results and arguments to re-entered closures cross the same UTF-16 boundary.
  const encode = (value, self) => {
    const r = withStringFlags(() => encodeValue(value, fns, self));
    return JSON.stringify(r.lone || r.mapped ? { __oxsStrings: r.value, lone: r.lone, mapped: r.mapped } : r.value);
  };
  // Compiled-file functions given to callbacks run on the compiler thread, one per closure.
  const made = new Map();
  const closure = ([owner, idx]) => {
    const key = `${owner}:${idx}`;
    let fn = made.get(key);
    if (fn === undefined) {
      if (made.size >= 4096) made.clear();
      fn = runClosure(owner, idx);
      Object.defineProperty(fn, 'name', { value: 'evaluatedFn' });
      made.set(key, fn);
    }
    return fn;
  };
  const runClosure = (owner, idx) => (...a) => {
    const before = state.thrown;
    let reply;
    try {
      reply = native.callClosure(owner, idx, encode(a), callJs);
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
  // Check functions lazily. Unused env entries must not affect a compilation.
  const callable = (entry) => {
    if (entry.checkThis) {
      const source = Function.prototype.toString.call(entry.fn);
      if (source.includes('this') && native.usesThis(source)) {
        throw new TypeError('StyleX compile-time functions must be pure and cannot use `this`. Pass the value as an argument instead.');
      }
      entry.checkThis = false;
    }
    return entry.fn;
  };
  const target = (id) => (fns[id]?.fn !== undefined ? callable(fns[id]) : fns[id]?.obj);
  const refs = { closure, fn: target, obj: target };
  // A request on a host value (crate::eval::host_op). A throw goes out as the callback's.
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
      case 'arrayFrom':
        return [Array.from(...args.slice(1)), undefined];
      case 'math':
        return [Math[args[1]](...args.slice(2)), undefined];
      case 'strmethod':
        // Use Node's ICU data and regular expression engine (crate::builtins::host_string_method).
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
      else value = Reflect.apply(callable(entry), entry.self, args);
    } catch (e) {
      if (entry.internal) return JSON.stringify({ __oxsErr: errText(e) });
      state.thrown = e;
      return '{"__oxsErr":"host callback threw"}';
    }
    try {
      return encode(value, self);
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

// Rethrows like @babel/core. The file name prefixes the message, and a code is set.
function babelRethrow(e, filename) {
  e.message = `${filename != null ? path.resolve(String(filename)) : 'unknown file'}: ${e.message}`;
  if (!e.code) e.code = 'BABEL_TRANSFORM_ERROR';
  throw e;
}

const fnIds = new WeakMap();
const symbolIds = new Map();
let nextFnId = 0;
const idOf = (v) => {
  const ids = typeof v === 'symbol' ? symbolIds : fnIds;
  let id = ids.get(v);
  if (id === undefined) {
    // Symbols are WeakMap keys only from Node 20, so their Map is bounded. Ids are never reused.
    if (ids === symbolIds && ids.size >= 1024) ids.clear();
    id = ++nextFnId;
    ids.set(v, id);
  }
  return id;
};
// Whether encodeValue sends `v` as data. Others cross as live references and key by identity.
const plain = new WeakMap();
function isPlain(v) {
  let p = plain.get(v);
  if (p === undefined) {
    p = isPlainData(v);
    plain.set(v, p);
  }
  return p;
}
// Both cache keys and snapshots must distinguish an absent slot from an own undefined.
const HOLE = Symbol('array hole');
const arraySlot = (a, i) => (i in a ? a[i] : HOLE);

// A string that is equal for equal options. Functions, symbols and host objects key by identity.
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
  if (!isPlain(v)) return `o${idOf(v)}`;
  // A cycle crosses as a reference to the object it meets again (encodeValue), so key its identity.
  if (seen.has(v)) return `o${idOf(v)}`;
  seen.add(v);
  let out;
  if (Array.isArray(v)) {
    out = '[';
    for (let i = 0; i < v.length; i++) out += `${keyOf(arraySlot(v, i), seen)},`;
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
    // The options' own functions and host objects. Callbacks add more, released per transform.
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

// Babel reads plugin options for every file, so in-place changes count. Each cache hit is checked
// against a snapshot of the options' keys and leaves. Data deeper than SNAP_DEPTH gets none.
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
    for (let i = 0; i < v.length; i++) if (!snapValue(arraySlot(v, i), out, depth + 1)) return false;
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
      i = matchValue(arraySlot(v, j), snap, i);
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

// Options that differ only in a string `classNamePrefix` share a compiler. The prefix goes with
// each transform. This runs per file, so it is a loop (V8 compiles a regex on its second use).
function sharedPrefix(opts) {
  const prefix = opts.classNamePrefix;
  if (typeof prefix !== 'string') return undefined;
  for (let i = 0; i < prefix.length; i++) {
    const c = prefix.charCodeAt(i);
    if (c >= 0xd800 && c <= 0xdfff) return undefined;
  }
  return prefix;
}

// Whether `opts` matches the snapshot. With `shared`, a shareable string prefix may differ.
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

// The last few option sets seen, so callers reusing options skip building a key.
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

// `inputSourceMap` as text. A map object or JSON, or `true` for the file's sourceMappingURL.
function inputMapText(m) {
  if (m == null || m === false) return undefined;
  if (m === true) return 'true';
  return typeof m === 'string' ? m : JSON.stringify(m);
}

// Maps the compiler's lone surrogates (U+10F800 + (unit - 0xD800)) back to code units.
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
// The packed form (host.rs rules_packed): \u0002, then class \0 ltr \0 rtl \0 priority per rule,
// joined by \0, with \u0001 for a null rtl. About 3x faster than JSON.parse.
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

// Transforms run in this process (js/index.js keeps a code cache that covers them).
let transforms = 0;

// Drops references callbacks added during a transform, so a cached compiler does not keep them.
function releaseTransient(entry) {
  const { fns, ownFns } = entry;
  if (fns.length <= ownFns) return;
  if (fns.refIds !== undefined) for (let id = ownFns; id < fns.length; id++) if (fns[id].obj !== undefined) fns.refIds.delete(fns[id].obj);
  fns.length = ownFns;
}

// `prefixHostThrows` adds Babel's file name prefix to callback throws (Babel adds it in babel.js).
// `lineMap` maps reprint lines for debug data (Opts::line_map).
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
      // @babel/core resolves the file name against the working directory before plugins see it.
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
  const mapText = out.map;
  const result = {
    code: out.code ?? code,
    map: null,
    metadata: { stylex: parseRules(out.rules, out.tagged) },
    warnings: out.warnings,
    // A copy, since the compiler's list outlives this file.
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
  // The edits as applied, for js/babel.js (UTF-8 byte offsets and each edit's text).
  if (out.edits != null) Object.defineProperty(result, 'edits', { value: { list: out.edits, texts: out.editTexts } });
  return result;
}

/**
 * transformSync(code, options) -> { code, map, metadata: { stylex }, warnings, errors }
 * Errors carry `loc` ({line, column}) and `endLoc`. `errors` are Babel's option diagnostics.
 */
function transformSync(code, options = {}) {
  const get = (k) => options && options[k];
  return transformWith(options || {}, code, get('filename'), get('__parserPlugins'), get('inputSourceMap'), true);
}

// The `flow` mode Babel's parser plugins imply. `typescript` without `flow` turns Flow off.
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
 * Reuse it across files. `parserPlugins` are Babel's and set the Flow mode.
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
  // Only text with lone surrogates needs the (much slower) replacer.
  const json = JSON.stringify(normalized);
  const text = /\\ud[89a-f]/.test(json)
    ? withStringFlags(() => JSON.stringify(normalized, (_k, v) => (typeof v === 'string' ? encodeLoneString(v) : v)))
    : { value: json, lone: false };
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
// The Babel plugin, lazy since babel.js requires this file.
Object.defineProperty(module.exports, 'babelPlugin', {
  enumerable: true,
  get: () => require('./babel.js'),
});
