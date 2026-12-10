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

// A failed check. The original returns `new Error(message)`, and unions and objects build and
// drop several on every valid options object (each union branch that does not match). Capturing
// an Error's stack trace made validating one options object cost about 130 µs. A CheckError
// keeps the message without the stack. Parts of a message that only depend on the checks (an
// object's description of its shape, a union's list of branches) are built when the message is
// read, which on valid options is never. `JSON.stringify(value)` still runs when the check
// fails, as in the original (with `indent` where the original had it), so a value JSON cannot
// print throws where it did. `isFail` also
// accepts a real Error, as a check may return one.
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

const z = {
  array,
  boolean,
  func,
  isFail,
  literal,
  logAndDefault,
  nullish,
  object,
  objectOf,
  optional,
  string,
  unionOf,
  PREFIX,
};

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

const checkModuleResolution = z.unionOf(
  z.object({
    type: z.literal('commonJS'),
    rootDir: z.unionOf(z.nullish(), z.string()),
    themeFileExtension: z.unionOf(z.nullish(), z.string()),
  }),
  z.object({
    type: z.literal('haste'),
    themeFileExtension: z.unionOf(z.nullish(), z.string()),
  }),
  z.object({
    type: z.literal('custom'),
    themeFileExtension: z.unionOf(z.nullish(), z.string()),
    filePathResolver: z.func(),
    getCanonicalFilePath: z.func(),
  }),
  z.object({
    type: z.literal('experimental_crossFileParsing'),
    rootDir: z.string(),
    themeFileExtension: z.unionOf(z.nullish(), z.string()),
  }),
);

const checkImportSources = z.array(z.unionOf(z.string(), z.object({ from: z.string(), as: z.string() })));

const checkRuntimeInjection = z.unionOf(z.boolean(), z.string(), z.object({ from: z.string(), as: z.string() }));

const checkEnv = (value, name = 'options.env') => {
  if (typeof value !== 'object' || value == null || Array.isArray(value)) {
    return new Error(`Expected (${name}) to be an object, but got \`${String(JSON.stringify(value))}\`.`);
  }
  return value;
};

const checkAliases = z.unionOf(z.nullish(), z.objectOf(z.unionOf(z.string(), z.array(z.string()))));

// Bridge JSON (INTERFACES.md). A function becomes {"__oxsFn": id}, an index into `fns`
// ({fn, self}: `self` is the object holding it, Babel's `this` for the call). Values JSON
// cannot hold become {"__oxs": "undefined" | "NaN" | "Infinity" | "-Infinity" | "-0"}.
// Lone surrogates cannot cross as JSON text into Rust. Each becomes the private-use character
// U+10F800 + (unit - 0xD800), and the compiler maps them back (stylex_utils::lone).
// `stringFlags` records whether a value needed that, or already held that range.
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

function encodeValue(value, fns, self = undefined, seen = new Set()) {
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
  if (seen.has(value) || !isPlainData(value)) return hostRef(value, fns);
  seen.add(value);
  let out;
  if (Array.isArray(value)) {
    // A hole reads as undefined.
    out = [];
    for (let i = 0; i < value.length; i++) out.push(i in value ? encodeValue(value[i], fns, value, seen) : { __oxs: 'undefined' });
  } else {
    out = {};
    for (const k of Object.keys(value)) out[encodeString(k)] = encodeValue(value[k], fns, value, seen);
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
  const check = (c, value, def, name) => z.logAndDefault(c, value, def, name, errors);

  const dev = check(z.boolean(), options.dev ?? DEFAULTS.dev, false, 'options.dev');
  const debug = check(z.boolean(), options.debug ?? dev, false, 'options.debug');
  const enableDebugDataProp = check(z.boolean(), options.enableDebugDataProp ?? debug, false, 'options.enableDebugDataProp');
  const enableDevClassNames = check(z.boolean(), options.enableDevClassNames ?? dev, dev, 'options.enableDevClassNames');
  const enableFontSizePxToRem = check(
    z.boolean(),
    options.enableFontSizePxToRem ?? DEFAULTS.enableFontSizePxToRem,
    false,
    'options.enableFontSizePxToRem',
  );
  const enableInlinedConditionalMerge = check(
    z.boolean(),
    options.enableInlinedConditionalMerge ?? DEFAULTS.enableInlinedConditionalMerge,
    true,
    'options.enableInlinedConditionalMerge',
  );
  const enableMinifiedKeys = check(
    z.boolean(),
    options.enableMinifiedKeys ?? DEFAULTS.enableMinifiedKeys,
    true,
    'options.enableMinifiedKeys',
  );
  const enableMediaQueryOrder = check(
    z.boolean(),
    options.enableMediaQueryOrder ?? DEFAULTS.enableMediaQueryOrder,
    true,
    'options.enableMediaQueryOrder',
  );
  const enableLegacyValueFlipping = check(
    z.boolean(),
    options.enableLegacyValueFlipping ?? DEFAULTS.enableLegacyValueFlipping,
    false,
    'options.enableLegacyValueFlipping',
  );
  const enableLogicalStylesPolyfill = check(
    z.boolean(),
    options.enableLogicalStylesPolyfill ?? DEFAULTS.enableLogicalStylesPolyfill,
    false,
    'options.enableLogicalStylesPolyfill',
  );
  const enableLTRRTLComments = check(
    z.boolean(),
    options.enableLTRRTLComments ?? DEFAULTS.enableLTRRTLComments,
    false,
    'options.enableLTRRTLComments',
  );
  const sxPropName = check(z.unionOf(z.string(), z.literal(false)), options.sxPropName ?? 'sx', 'sx', 'options.sxPropName');
  const test = check(z.boolean(), options.test ?? DEFAULTS.test, false, 'options.test');
  const configRuntimeInjection = check(checkRuntimeInjection, options.runtimeInjection ?? false, false, 'options.runtimeInjection');
  const runtimeInjection =
    configRuntimeInjection === true
      ? DEFAULT_INJECT_PATH
      : configRuntimeInjection === false
        ? undefined
        : configRuntimeInjection;
  const classNamePrefix = check(z.string(), options.classNamePrefix ?? DEFAULTS.classNamePrefix, 'x', 'options.classNamePrefix');
  const importSources = check(checkImportSources, options.importSources ?? DEFAULTS.importSources, [], 'options.importSources');
  const styleResolution = check(
    z.unionOf(z.literal('application-order'), z.literal('property-specificity'), z.literal('legacy-expand-shorthands')),
    options.styleResolution ?? DEFAULTS.styleResolution,
    'application-order',
    'options.styleResolution',
  );
  const propertyValidationMode = check(
    z.unionOf(z.literal('throw'), z.literal('warn'), z.literal('silent')),
    options.propertyValidationMode ?? DEFAULTS.propertyValidationMode,
    'silent',
    'options.propertyValidationMode',
  );
  const moduleResolution = check(
    z.unionOf(z.nullish(), checkModuleResolution),
    options.unstable_moduleResolution,
    null,
    'options.unstable_moduleResolution',
  );
  const treeshakeCompensation = check(
    z.boolean(),
    options.treeshakeCompensation ?? DEFAULTS.treeshakeCompensation,
    false,
    'options.treeshakeCompensation',
  );
  const env = check(checkEnv, options.env ?? {}, {}, 'options.env');
  const aliasesOption = check(checkAliases, options.aliases, null, 'options.aliases');
  const aliases =
    aliasesOption == null
      ? aliasesOption
      : Object.fromEntries(Object.entries(aliasesOption).map(([k, v]) => [k, typeof v === 'string' ? [v] : v]));
  const debugFilePath = check(z.optional(z.func()), options.debugFilePath, undefined, 'options.debugFilePath');
  const rewriteAliases = typeof options.rewriteAliases === 'boolean' ? options.rewriteAliases : false;

  const fns = [];
  const envStrings = withStringFlags(() => encodeValue(env, fns));
  const nativeEnv = envStrings.value;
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
    classNamePrefix,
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
  // oxs only, set by babel.js: mark folded JSX props for the adapter (Opts::jsx_fold_marker).
  if (options.__oxsJsxFoldMarker === true) native.jsxFoldMarker = true;
  // oxs only, set by babel.js: Babel parsed the file as a script (Opts::script).
  if (options.__oxsScript === true) native.script = true;
  // Babel's own `sourceMaps` (true, 'inline' or 'both') asks for a map (emit). Off by default.
  if (options.sourceMaps === true || options.sourceMaps === 'inline' || options.sourceMaps === 'both') native.sourceMaps = true;
  return { native, errors, fns, aliases };
}

module.exports = { normalizeOptions, encodeValue, decodeValue, withStringFlags, encodeString, DEFAULTS, PREFIX: z.PREFIX };
