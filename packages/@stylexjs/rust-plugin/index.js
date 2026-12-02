/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

const path = require('node:path');
const { codeFrameColumns } = require('@babel/code-frame');

let binding;
function getBinding() {
  if (binding == null) {
    const filename = `stylex.${process.platform}-${process.arch}.node`;
    try {
      binding = require(path.join(__dirname, 'native', filename));
    } catch (cause) {
      throw new Error(
        `The StyleX native compiler for ${process.platform}-${process.arch} is not built. Run npm run build:native --workspace @stylexjs/rust-plugin.`,
        { cause },
      );
    }
  }
  return binding;
}

function sourcePosition(source, offset) {
  const prefix = Buffer.from(source).subarray(0, offset).toString('utf8');
  const lines = prefix.split(/\r\n|[\n\r\u2028\u2029]/u);
  return { line: lines.length, column: lines[lines.length - 1].length + 1 };
}

// `file` is the absolute filename, or undefined for Babel's 'unknown' label.
function rethrowDiagnostic(cause, source, file) {
  const prefix = 'STYLEX_DIAGNOSTIC:';
  if (!cause.message?.startsWith(prefix)) throw cause;
  const diagnostic = JSON.parse(cause.message.slice(prefix.length));
  const parse = diagnostic.kind === 'parse';
  const filename = file ?? (parse ? 'unknown' : 'unknown file');
  let message = diagnostic.message;
  let start;
  if (diagnostic.range) {
    start = sourcePosition(source, diagnostic.range.start);
    const end = sourcePosition(source, diagnostic.range.end);
    // Babel's parser errors end with the position, e.g. "(1:6)".
    if (parse) message += ` (${start.line}:${start.column - 1})`;
    const location = { start };
    if (end.line === start.line) location.end = end;
    message += `\n${codeFrameColumns(source, location, { highlightCode: false })}`;
  }
  const Constructor =
    parse || diagnostic.name === 'SyntaxError' ? SyntaxError : Error;
  const error = new Constructor(`${filename}: ${message}`, { cause });
  // The error fields tooling (bundler overlays, Jest) reads from Babel's errors.
  error.code = parse ? 'BABEL_PARSE_ERROR' : 'BABEL_TRANSFORM_ERROR';
  if (parse && start != null) {
    error.loc = {
      line: start.line,
      column: start.column - 1,
      index: Buffer.from(source)
        .subarray(0, diagnostic.range.start)
        .toString('utf8').length,
    };
    error.pos = error.loc.index;
  }
  error.stylexDiagnostic = diagnostic;
  throw error;
}

// Report an exception once; retained compiler functions outlive the transform.
function takeThrown(host) {
  const { thrown } = host.state;
  host.state.hasThrown = false;
  host.state.thrown = undefined;
  return thrown;
}

// Wraps an escaping exception in place, in strict mode, as Babel's `run` does,
// so a thrown string, null or frozen error fails with Babel's own TypeError.
function babelTransformError(e, label) {
  e.message = `${label}: ${e.message}`;
  if (!e.code) {
    e.code = 'BABEL_TRANSFORM_ERROR';
  }
  return e;
}

const MAX_NESTED_TRANSFORMS = 64;
let depth = 0;

// Parity runs: STYLEX_CAPTURE_CALLS=<file> appends every call and its result,
// so runs through different front ends can be compared byte for byte.
let captureSeq = 0;
function capture(source, filename, output, error) {
  const file = process.env.STYLEX_CAPTURE_CALLS;
  if (!file) return;
  let result = null;
  if (output != null) {
    result = {};
    for (const key of Object.keys(output)) {
      const value = output[key];
      result[key] = typeof value === 'function' ? '[function]' : value;
    }
  }
  let line;
  try {
    line = JSON.stringify({
      seq: captureSeq++,
      test: globalThis.expect?.getState?.().currentTestName ?? null,
      filename,
      source,
      result,
      error: error == null ? null : String(error && error.message),
    });
  } catch (e) {
    line = JSON.stringify({
      seq: captureSeq - 1,
      filename,
      unserializable: String(e),
    });
  }
  require('node:fs').appendFileSync(file, line + '\n');
}

function transformSync(source, options = {}) {
  if (typeof source !== 'string') {
    throw new TypeError('StyleX transformSync expects JavaScript source text');
  }
  const {
    filename: givenFilename,
    // Internal, set by babel.js, whose exceptions Babel wraps; never forwarded.
    __errorsHandledByBabel: handledByBabel,
    ...rest
  } = options;
  const unnamed = givenFilename === undefined;
  const filename = unnamed ? 'unknown.js' : givenFilename;
  // A nameless file compiles with an empty name, as Babel's plugin does.
  const pluginOptions = unnamed
    ? { ...rest, __sourceFileName: '' }
    : { ...rest };
  // Called directly, the compiler parses every file, as Babel does, so a
  // grammar error is reported even in a file without StyleX. Through the
  // Babel plugin, Babel has parsed the file already.
  if (handledByBabel == null && !('__preParseGate' in pluginOptions)) {
    pluginOptions.__preParseGate = false;
  }
  // Babel resolves `filename` against the working directory.
  const file =
    typeof givenFilename === 'string' ? path.resolve(givenFilename) : undefined;
  const label = file ?? 'unknown file';
  const userThrow = (host) => {
    const thrown = takeThrown(host);
    if (handledByBabel != null && typeof handledByBabel === 'object') {
      handledByBabel.userThrew = true;
      return thrown;
    }
    return babelTransformError(thrown, label);
  };
  // Babel's maps carry `file`/`sourceRoot` as undefined, so drop only those.
  const { inputSourceMap } = pluginOptions;
  if (
    inputSourceMap != null &&
    typeof inputSourceMap === 'object' &&
    !Array.isArray(inputSourceMap)
  ) {
    pluginOptions.inputSourceMap = Object.fromEntries(
      Object.entries(inputSourceMap).filter(([, value]) => value !== undefined),
    );
  }
  const host = require('./host').createHost(
    pluginOptions,
    filename,
    getBinding(),
  );
  // Past this native nesting depth V8 could not report a stack overflow safely.
  if (depth >= MAX_NESTED_TRANSFORMS) {
    throw new RangeError('Maximum call stack size exceeded');
  }
  let output;
  depth++;
  try {
    output = getBinding().transformSync(
      source,
      filename,
      host.options,
      host.invoke,
    );
    capture(source, filename, output, null);
  } catch (cause) {
    capture(source, filename, null, cause);
    // A user callback threw: propagate its exception, as Babel does.
    if (host.state.hasThrown) throw userThrow(host);
    if (require('./host').stackOverflow(cause)) {
      throw new RangeError('Maximum call stack size exceeded');
    }
    rethrowDiagnostic(cause, source, file);
  } finally {
    depth--;
  }
  if (host.state.hasThrown) throw userThrow(host);
  const { map, metadata, errors, warnings } = JSON.parse(output.json);
  return { code: output.code, map, metadata, errors, warnings };
}

async function transform(source, options = {}) {
  return transformSync(source, options);
}

function processStylexRules(rules, options = {}) {
  // Mirror the JS compiler's tolerance of extra entries and odd priorities.
  const normalized = Array.from(rules, (rule) => {
    const priority = Number(rule[2]);
    // JSON has no NaN or Infinity; Babel inserts `String(constVal)`, so pass that text.
    const fields = rule[1];
    const constVal = fields?.constVal;
    return [
      rule[0],
      typeof constVal === 'number' && !Number.isFinite(constVal)
        ? { ...fields, constVal: String(constVal) }
        : fields,
      Number.isFinite(priority) ? priority : String(priority),
    ];
  });
  return getBinding().processStylexRules(JSON.stringify(normalized), options);
}

/** The parsers this build includes (`parser` option values), default first. */
function parsers() {
  return getBinding().parsers();
}

module.exports = { transformSync, transform, processStylexRules, parsers };
