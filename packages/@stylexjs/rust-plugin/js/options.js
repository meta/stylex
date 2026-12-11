/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */
'use strict';
const nodeUtil = require('node:util');

// Plugin options: the Babel plugin's validation, defaults and fall-back-and-warn
// behavior (@stylexjs/babel-plugin src/utils/state-manager.js `setOptions`).
//
// normalizeOptions(options) -> {
//   native,   // plain JSON object for the Rust side, every option validated and defaulted
//   errors,   // Babel's console.error lines for invalid options, in Babel's order
//   fns,      // JS functions Rust may call back, by id: [{ fn, self }]
//   aliases,  // normalized aliases
// }
//
// Unknown options are ignored, as Babel ignores them.

// ---------------------------------------------------------------- checks
//
// Option checks with the Babel plugin's exact messages. Ported from
// @stylexjs/babel-plugin src/utils/validate.js (MIT). Messages must not drift:
// tests and the golden fixtures compare them byte for byte. They live in this file, not in
// their own module: each extra module costs a fresh process about 0.4 ms to load.

// A failed check. Babel's validators return `new Error(message)`, and unions and objects build and
// drop several for every valid options object, which is slow with stack traces. A CheckError
// keeps only the message, and builds the parts that depend only on the checks (an object's shape,
// a union's branches) when the message is read. `JSON.stringify(value)` still runs when a check
// fails, as in Babel, so a value JSON cannot print throws where it did. `isFail` also accepts a
// real Error.
class CheckError {
  constructor(message) {
    this.text = message;
  }
  get message() {
    if (typeof this.text === 'function') this.text = this.text();
    return this.text;
  }
}
const isFail = (x) => x instanceof CheckError || x instanceof Error;

const defaultMessage = (expected) => (value, name) =>
  name
    ? `Expected (${name}) to be ${expected}, but got \`${JSON.stringify(value)}\`.`
    : expected;

const defaultUnionMessage = (expected) => (value, name) =>
  name ? `Expected (${name}) to be ${expected}` : expected;

const defaultObjectMessage = (expected) => (value, name) =>
  name ? `Expected (${name}) to be ${expected} but:` : expected;

const indent = (str) =>
  str
    .split('\n')
    .filter((line) => !line.trim().startsWith('But got:'))
    .map((line) => (line.includes(', but got') ? line.replace(/, but got.+$/, '') : line))
    .map((line) => (line.trim()[0] === '-' ? line : `- ${line}`))
    .map((line) => `\n\t${line}`)
    .join('');

const string =
  (message = defaultMessage('a string')) =>
  (value, name) =>
    typeof value !== 'string' ? new CheckError(message(value, name)) : value;

const nullish =
  (message = defaultMessage('`null` or `undefined`')) =>
  (value, name) =>
    value == null ? value : new CheckError(message(value, name));

const optional = (check) => (value, name) => (value === undefined ? undefined : check(value, name));

const boolean =
  (message = defaultMessage('a boolean')) =>
  (value, name) =>
    typeof value !== 'boolean' ? new CheckError(message(value, name)) : value;

const func =
  (message = defaultMessage('a function')) =>
  (value, name) =>
    typeof value !== 'function' ? new CheckError(message(value, name)) : value;

const literal =
  (expected, message = defaultMessage(`the literal ${JSON.stringify(expected)}`)) =>
  (value, name) =>
    value === expected ? expected : new CheckError(message(value, name));

const array =
  (check, message = defaultMessage('an array')) =>
  (value, name = 'array') => {
    if (!Array.isArray(value)) return new CheckError(message(value, name));
    const validated = value.map((item, i) => check(item, name ? `${name}[${i}]` : undefined));
    const errors = validated.filter((item) => isFail(item));
    if (errors.length > 0) {
      const list = errors.map((item) => '\t' + item.message).join('\n');
      return new CheckError(`Failed to validate ${name}:\n${list}`);
    }
    return validated.filter((item) => !isFail(item));
  };

const object =
  (shape, message = defaultMessage('an object where:')) =>
  (value, name) => {
    if (typeof value !== 'object' || value == null) return new CheckError(message(value, name));
    const result = {};
    for (const key in shape) {
      const check = shape[key];
      const item = check(value[key], name ? `${name}.${key}` : `obj.${key}`);
      if (isFail(item)) {
        const head = message(value, name);
        const got = indent(JSON.stringify(value));
        return new CheckError(() => {
          const description = Object.entries(shape)
            .map(([k, c]) => {
              let msg = c(Symbol()).message;
              if (msg.includes('\n')) msg = indent(indent(msg)).split('\n').slice(1).join('\n');
              return `\t- Expected "${k}": to be ${msg}`;
            })
            .join('\n');
          return `${head}\n${description}\nBut got: ${got}`;
        });
      }
      result[key] = item;
    }
    return result;
  };

const objectOf =
  (check, message = defaultObjectMessage('an object')) =>
  (value, name) => {
    if (typeof value !== 'object' || value == null) return new CheckError(message(value, name));
    const result = {};
    for (const key in value) {
      const item = check(value[key], name ? `${name}.${key}` : `With the key '${key}':`);
      if (isFail(item)) {
        return new CheckError(`${message(value, name)}${indent(item.message)}\nBut got: ${indent(JSON.stringify(value))}`);
      }
      result[key] = item;
    }
    return result;
  };

// unionOf, unionOf3 and unionOf4 in the original: one variadic helper, same messages.
const unionOf =
  (...checks) =>
  (value, name) => {
    const errors = [];
    for (const check of checks) {
      const r = check(value);
      if (!isFail(r)) return r;
      errors.push(r);
    }
    const head = defaultUnionMessage('one of')(value, name);
    const got = JSON.stringify(value);
    return new CheckError(() => `${head}${errors.map((e) => indent(e.message)).join('')}\nBut got: ${got}`);
  };

const PREFIX = '[@stylexjs/babel-plugin]';

// Babel logs `console.error(PREFIX, message)` and falls back to the default.
// Here the message is collected (prefix joined with a space, as the console
// would print it) so callers decide where it goes.
function logAndDefault(check, value, def, name, errors) {
  const result = check(value, name);
  if (isFail(result)) {
    errors.push(`${PREFIX} ${result.message}`);
    return def;
  }
  return result;
}

// ---------------------------------------------------------------- options

const DEFAULT_INJECT_PATH = '@stylexjs/stylex/lib/stylex-inject';

// The plugin's `defaultOptions` (src/shared/utils/default-options.js) on main.
const DEFAULTS = {
  classNamePrefix: 'x',
  dev: false,
  debug: false,
  propertyValidationMode: 'silent',
  enableDevClassNames: false,
  enableDebugDataProp: true,
  enableFontSizePxToRem: false,
  enableInlinedConditionalMerge: true,
  enableMediaQueryOrder: true,
  enableLegacyValueFlipping: false,
  enableLogicalStylesPolyfill: false,
  enableLTRRTLComments: false,
  enableMinifiedKeys: true,
  styleResolution: 'application-order',
  importSources: [],
  treeshakeCompensation: false,
  test: false,
};

const checkModuleResolution = unionOf(
  object({
    type: literal('commonJS'),
    rootDir: unionOf(nullish(), string()),
    themeFileExtension: unionOf(nullish(), string()),
  }),
  object({
    type: literal('haste'),
    themeFileExtension: unionOf(nullish(), string()),
  }),
  object({
    type: literal('custom'),
    themeFileExtension: unionOf(nullish(), string()),
    filePathResolver: func(),
    getCanonicalFilePath: func(),
  }),
  object({
    type: literal('experimental_crossFileParsing'),
    rootDir: string(),
    themeFileExtension: unionOf(nullish(), string()),
  }),
);

const checkImportSources = array(unionOf(string(), object({ from: string(), as: string() })));

const checkRuntimeInjection = unionOf(boolean(), string(), object({ from: string(), as: string() }));

const checkEnv = (value, name = 'options.env') => {
  if (typeof value !== 'object' || value == null || Array.isArray(value)) {
    return new Error(`Expected (${name}) to be an object, but got \`${String(JSON.stringify(value))}\`.`);
  }
  return value;
};

const checkAliases = unionOf(nullish(), objectOf(unionOf(string(), array(string()))));

// Lone surrogates (see the bridge JSON format above encodeValue). `stringFlags` records whether a
// value needed mapping, or already held the mapped range.
const SURROGATE = /[\uD800-\uDFFF]/;
const LONE = /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/g;
const MAPPED_RANGE = /[\u{10F800}-\u{10FFFF}]/u;
const stringFlags = { lone: false, mapped: false };
function encodeString(s) {
  if (!SURROGATE.test(s)) return s;
  if (MAPPED_RANGE.test(s)) stringFlags.mapped = true;
  const out = s.replace(LONE, (c) => String.fromCodePoint(0x10f800 + c.charCodeAt(0) - 0xd800));
  if (out !== s) stringFlags.lone = true;
  return out;
}
// Runs `encode` and returns its result with the flags it raised.
function withStringFlags(encode) {
  stringFlags.lone = false;
  stringFlags.mapped = false;
  const value = encode();
  return { value, lone: stringFlags.lone, mapped: stringFlags.mapped };
}

// Plain data crosses as JSON. Any other object (a class instance, Map, Date, proxy, object with
// getters, or one met again in a cycle) and symbols cross as a reference into `fns`
// ({__oxsRef, t}), which the compiler reads from live, as Babel does.
function isPlainData(value) {
  if (nodeUtil.types.isProxy(value)) return false;
  const proto = Object.getPrototypeOf(value);
  if (Array.isArray(value) ? proto !== Array.prototype : proto !== Object.prototype && proto !== null) return false;
  const descriptors = Object.getOwnPropertyDescriptors(value);
  for (const k in descriptors) if (descriptors[k].get !== undefined || descriptors[k].set !== undefined) return false;
  return true;
}
function hostRef(value, fns) {
  if (!Object.hasOwn(fns, 'refIds')) Object.defineProperty(fns, 'refIds', { value: new Map() });
  let id = fns.refIds.get(value);
  if (id === undefined) {
    fns.push({ obj: value });
    id = fns.length - 1;
    fns.refIds.set(value, id);
  }
  return { __oxsRef: id, t: typeof value === 'symbol' ? 'symbol' : 'object' };
}

// JSON nesting the compiler reads back (serde_json stops at 128 levels, and a reply wraps the
// value in two more). Deeper objects and arrays cross as references and are read live.
const MAX_JSON_DEPTH = 100;

// Bridge JSON, the format of values that cross between JS and Rust. It is plain JSON plus
// single-key objects for what JSON cannot hold:
//   {__oxsFn: id}                   a JS function, `fns[id]` is {fn, self}
//   {__oxsRef: id, t}               a value read live through HOST_OP, `t` is 'object' or 'symbol'
//   {__oxsClosure: [owner, index]}  a function from the compiled file (see runClosure in main.js)
//   {__oxs: 'undefined'}            also 'NaN', 'Infinity', '-Infinity' and '-0'
// Lone surrogates cannot cross as JSON text. encodeString maps each lone UTF-16 unit to
// U+10F800 + (unit - 0xD800), and Rust maps it back (stylex_css::utils::lone).
// The Rust side is Val::to_bridge_json and from_bridge_json in crates/stylex_oxc/src/value.rs.
function encodeValue(value, fns, self = undefined, seen = new Set(), depth = 0) {
  switch (typeof value) {
    case 'string':
      return encodeString(value);
    case 'function':
      fns.push({ fn: value, self });
      return { __oxsFn: fns.length - 1 };
    case 'undefined':
      return { __oxs: 'undefined' };
    case 'number':
      if (Number.isNaN(value)) return { __oxs: 'NaN' };
      if (value === Infinity) return { __oxs: 'Infinity' };
      if (value === -Infinity) return { __oxs: '-Infinity' };
      if (value === 0 && 1 / value < 0) return { __oxs: '-0' };
      return value;
    case 'bigint':
      return Number(value);
    case 'symbol':
      return hostRef(value, fns);
    case 'object':
      break;
    default:
      return value;
  }
  if (value === null) return null;
  if (seen.has(value) || depth >= MAX_JSON_DEPTH || !isPlainData(value)) return hostRef(value, fns);
  seen.add(value);
  let out;
  if (Array.isArray(value)) {
    // A hole reads as undefined.
    out = [];
    for (let i = 0; i < value.length; i++) out.push(i in value ? encodeValue(value[i], fns, value, seen, depth + 1) : { __oxs: 'undefined' });
  } else {
    out = {};
    for (const k of Object.keys(value)) out[encodeString(k)] = encodeValue(value[k], fns, value, seen, depth + 1);
  }
  seen.delete(value);
  return out;
}

// `refs.closure([owner, idx])` gives the function for a function from the compiled file, and
// `refs.fn(id)` the caller's function an `env` value handed over.
function decodeValue(value, refs) {
  if (value == null || typeof value !== 'object') return value;
  if (Array.isArray(value)) return value.map((v) => decodeValue(v, refs));
  const keys = Object.keys(value);
  if (keys.length === 1 && keys[0] === '__oxsClosure') return refs ? refs.closure(value.__oxsClosure) : undefined;
  if (keys.length === 1 && keys[0] === '__oxsFn' && refs) return refs.fn(value.__oxsFn);
  if (keys.length === 1 && keys[0] === '__oxsRef' && refs) return refs.obj(value.__oxsRef);
  if (keys.length === 1 && keys[0] === '__oxs') {
    switch (value.__oxs) {
      case 'undefined':
        return undefined;
      case 'NaN':
        return NaN;
      case 'Infinity':
        return Infinity;
      case '-Infinity':
        return -Infinity;
      case '-0':
        return -0;
    }
  }
  const out = {};
  for (const k of keys) out[k] = decodeValue(value[k], refs);
  return out;
}

function normalizeOptions(input) {
  const options = input ?? {};
  const errors = [];
  const check = (c, value, def, name) => logAndDefault(c, value, def, name, errors);
  // A boolean option whose default is also its fall-back.
  const flag = (name) => check(boolean(), options[name] ?? DEFAULTS[name], DEFAULTS[name], `options.${name}`);

  const dev = check(boolean(), options.dev ?? DEFAULTS.dev, false, 'options.dev');
  const debug = check(boolean(), options.debug ?? dev, false, 'options.debug');
  const enableDebugDataProp = check(boolean(), options.enableDebugDataProp ?? debug, false, 'options.enableDebugDataProp');
  const enableDevClassNames = check(boolean(), options.enableDevClassNames ?? dev, dev, 'options.enableDevClassNames');
  const enableFontSizePxToRem = flag('enableFontSizePxToRem');
  const enableInlinedConditionalMerge = flag('enableInlinedConditionalMerge');
  const enableMinifiedKeys = flag('enableMinifiedKeys');
  const enableMediaQueryOrder = flag('enableMediaQueryOrder');
  const enableLegacyValueFlipping = flag('enableLegacyValueFlipping');
  const enableLogicalStylesPolyfill = flag('enableLogicalStylesPolyfill');
  const enableLTRRTLComments = flag('enableLTRRTLComments');
  const sxPropName = check(unionOf(string(), literal(false)), options.sxPropName ?? 'sx', 'sx', 'options.sxPropName');
  const test = flag('test');
  const configRuntimeInjection = check(checkRuntimeInjection, options.runtimeInjection ?? false, false, 'options.runtimeInjection');
  const runtimeInjection =
    configRuntimeInjection === true
      ? DEFAULT_INJECT_PATH
      : configRuntimeInjection === false
        ? undefined
        : configRuntimeInjection;
  const classNamePrefix = check(string(), options.classNamePrefix ?? DEFAULTS.classNamePrefix, 'x', 'options.classNamePrefix');
  const importSources = check(checkImportSources, options.importSources ?? DEFAULTS.importSources, [], 'options.importSources');
  const styleResolution = check(
    unionOf(literal('application-order'), literal('property-specificity'), literal('legacy-expand-shorthands')),
    options.styleResolution ?? DEFAULTS.styleResolution,
    'application-order',
    'options.styleResolution',
  );
  const propertyValidationMode = check(
    unionOf(literal('throw'), literal('warn'), literal('silent')),
    options.propertyValidationMode ?? DEFAULTS.propertyValidationMode,
    'silent',
    'options.propertyValidationMode',
  );
  const moduleResolution = check(
    unionOf(nullish(), checkModuleResolution),
    options.unstable_moduleResolution,
    null,
    'options.unstable_moduleResolution',
  );
  const treeshakeCompensation = flag('treeshakeCompensation');
  const env = check(checkEnv, options.env ?? {}, {}, 'options.env');
  const aliasesOption = check(checkAliases, options.aliases, null, 'options.aliases');
  const aliases =
    aliasesOption == null
      ? aliasesOption
      : Object.fromEntries(Object.entries(aliasesOption).map(([k, v]) => [k, typeof v === 'string' ? [v] : v]));
  const debugFilePath = check(optional(func()), options.debugFilePath, undefined, 'options.debugFilePath');
  const rewriteAliases = typeof options.rewriteAliases === 'boolean' ? options.rewriteAliases : false;

  const fns = [];
  // The prefix can hold lone surrogates too.
  const envStrings = withStringFlags(() => [encodeValue(env, fns), encodeString(classNamePrefix)]);
  const [nativeEnv, nativePrefix] = envStrings.value;
  const fnMarker = (fn) => {
    fns.push({ fn, self: undefined });
    return { __oxsFn: fns.length - 1 };
  };

  let nativeResolution = null;
  if (moduleResolution != null) {
    nativeResolution = { type: moduleResolution.type };
    if (moduleResolution.rootDir != null) nativeResolution.rootDir = moduleResolution.rootDir;
    if (moduleResolution.themeFileExtension != null)
      nativeResolution.themeFileExtension = moduleResolution.themeFileExtension;
    if (moduleResolution.type === 'custom') {
      const { filePathResolver, getCanonicalFilePath } = moduleResolution;
      // Babel calls filePathResolver(importPath, sourceFilePath, aliases).
      nativeResolution.filePathResolver = fnMarker((importPath, sourceFilePath) =>
        filePathResolver(importPath, sourceFilePath, aliases),
      );
      nativeResolution.getCanonicalFilePath = fnMarker((p) => getCanonicalFilePath(p));
    }
  }

  const native = {
    aliases,
    classNamePrefix: nativePrefix,
    debug,
    dev,
    enableDebugDataProp,
    enableDevClassNames,
    enableFontSizePxToRem,
    enableInlinedConditionalMerge,
    enableLegacyValueFlipping,
    enableLogicalStylesPolyfill,
    enableLTRRTLComments,
    enableMediaQueryOrder,
    enableMinifiedKeys,
    env: nativeEnv,
    importSources,
    propertyValidationMode,
    rewriteAliases,
    runtimeInjection: runtimeInjection ?? null,
    styleResolution,
    sxPropName,
    test,
    treeshakeCompensation,
    unstable_moduleResolution: nativeResolution,
    debugFilePath: debugFilePath == null ? null : fnMarker(debugFilePath),
    // oxs only: when to parse as Flow ('detect' by default, 'all' or true, false). See parse.rs.
    flow: options.flow ?? null,
    // oxs only: hermes-parser options for Flow lowering (reactRuntimeTarget, transformOptions).
    flowParserOptions: options.flowParserOptions ?? null,
  };
  if (envStrings.lone) native.__oxsLone = true;
  if (envStrings.mapped) native.__oxsMapped = true;
  // oxs only, set by babel.js: report the edits as runs copied from the source (Opts::edits).
  if (options.__oxsEdits === true) native.edits = true;
  // oxs only, set by babel.js: Babel parsed the file as a script (Opts::script).
  if (options.__oxsScript === true) native.script = true;
  // oxs only, set by babel.js: hermes-parser parsed the file (FlowOptions::hermes).
  if (options.__oxsHermesParsed === true) native.hermesParsed = true;
  // Babel's own `sourceMaps` (true, 'inline' or 'both') asks for a map (emit). Off by default.
  if (options.sourceMaps === true || options.sourceMaps === 'inline' || options.sourceMaps === 'both') native.sourceMaps = true;
  return { native, errors, fns, aliases };
}

module.exports = { normalizeOptions, encodeValue, decodeValue, withStringFlags, encodeString, isPlainData, PREFIX };
