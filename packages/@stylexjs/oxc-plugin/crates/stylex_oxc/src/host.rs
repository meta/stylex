//! The host boundary: napi entry points, JS callbacks, panic capture, error transport.
//! Owner: host. See INTERFACES.md at the repo root for the callback contract.
//!
//! Node creates one `Compiler` per options object (options are parsed and validated once) and
//! calls `transform(code, filename, callJs)` per file. `callJs` is passed only when the options
//! hold functions (env functions, custom resolvers, `debugFilePath`). Without it no caller is
//! installed and the hooks below return `None` at once, so the no-callback path is free.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use napi::bindgen_prelude::{FnArgs, Function};
use napi::{Env, Error, JsString, JsValue, Result, Status};
use napi_derive::napi;
use serde_json::{Value, json};

use crate::options::Opts;
use crate::stylesheet::{self, ProcessStylexRulesConfig, RuleEntry, UseLayers};
use crate::value::Val;

// Small allocations dominate a transform; mimalloc makes them cheaper than glibc's malloc.
#[cfg(all(feature = "mimalloc", not(test)))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

// ---------------------------------------------------------------- callbacks

/// The arguments of a JS callback as `callJs` takes them (INTERFACES.md).
pub fn encode_args(args: &[Val]) -> String {
  let args = Value::Array(args.iter().map(Val::to_bridge_json).collect()).to_string();
  if stylex_utils::lone::is_on() {
    escape_lone(&args)
  } else {
    args
  }
}

/// Reads the reply of `callJs(id, argsJson) -> resultJson` (INTERFACES.md). A thrown
/// callback replies `{"__oxsErr": message}`.
pub fn decode_reply(reply: &str) -> std::result::Result<Val, String> {
  let j: Value = serde_json::from_str(reply).map_err(|e| e.to_string())?;
  if let Some(m) = j.as_object()
    && m.len() == 1
    && let Some(e) = m.get("__oxsErr")
  {
    return Err(
      e.as_str()
        .map(String::from)
        .unwrap_or_else(|| e.to_string()),
    );
  }
  // js/index.js wraps a result whose strings needed `lone` mapping or hold its range.
  if let Some(m) = j.as_object()
    && let Some(v) = m.get("__oxsStrings")
  {
    if m.get("lone") == Some(&Value::Bool(true)) {
      stylex_utils::lone::set(true);
    }
    if m.get("mapped") == Some(&Value::Bool(true)) {
      MAPPED_INPUT.with(|c| c.set(true));
    }
    return Ok(crate::value::from_bridge_json(v));
  }
  Ok(crate::value::from_bridge_json(&j))
}

thread_local! {
  /// The transform's input holds characters in `stylex_utils::lone`'s range.
  static MAPPED_INPUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// JSON text with each mapped lone surrogate written as a `\uXXXX` escape, which JSON.parse
/// turns back into the code unit.
fn escape_lone(json: &str) -> String {
  use std::fmt::Write;
  let mut out = String::with_capacity(json.len());
  for c in json.chars() {
    match stylex_utils::lone::unit(c) {
      Some(u) => {
        let _ = write!(out, "\\u{u:04x}");
      },
      None => out.push(c),
    }
  }
  out
}

/// Outcome of a JS module resolver.
#[derive(Debug, Clone, PartialEq)]
pub enum Resolved {
  /// An absolute file path.
  File(String),
  /// The resolver ran and found nothing (Babel then treats the import as unresolved).
  NotFound,
}

/// Resolves `import_path` from `source_file` through the JS resolver: the custom
/// `filePathResolver`, or inside Jest the Babel commonJS algorithm when its `moduleResolve` is
/// mocked. `None` means there is no JS resolver, so resolve natively.
pub fn resolve_file(opts: &Opts, import_path: &str, source_file: &str) -> Option<Resolved> {
  let id = opts.resolver_fn?;
  let args = [Val::Str(import_path.into()), Val::Str(source_file.into())];
  Some(match crate::eval::call_js(id, &args)? {
    Ok(Val::Str(s)) if !s.is_empty() => Resolved::File(s),
    _ => Resolved::NotFound,
  })
}

/// The custom `getCanonicalFilePath(filePath)`. `None` when the options have none.
pub fn canonical_path(opts: &Opts, file: &str) -> Option<String> {
  let id = opts.canonical_fn?;
  match crate::eval::call_js(id, &[Val::Str(file.into())])? {
    Ok(v) => Some(v.to_js_string().unwrap_or_default()),
    Err(_) => None,
  }
}

/// `debugFilePath(absolutePath)` for debug data. `None` when the option is unset.
pub fn debug_file_path(opts: &Opts, abs: &str) -> Option<String> {
  let id = opts.debug_file_path_fn?;
  match crate::eval::call_js(id, &[Val::Str(abs.into())])? {
    Ok(v) => Some(v.to_js_string().unwrap_or_default()),
    Err(_) => None,
  }
}

// ---------------------------------------------------------------- transform

// ---------------------------------------------------------------- panics

thread_local! {
  /// Panics on this thread are caught and reported as errors while this is above zero.
  static QUIET: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Runs `f` with panics on this thread kept off stderr. The hook is installed once per process
/// and defers to the previous hook for every other panic, so threads never race to swap it.
pub fn quietly<R>(f: impl FnOnce() -> R) -> R {
  static HOOK: std::sync::Once = std::sync::Once::new();
  HOOK.call_once(|| {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
      if QUIET.try_with(|q| q.get() == 0).unwrap_or(true) {
        prev(info);
      }
    }));
  });
  struct Loud;
  impl Drop for Loud {
    fn drop(&mut self) {
      QUIET.with(|q| q.set(q.get() - 1));
    }
  }
  QUIET.with(|q| q.set(q.get() + 1));
  let _loud = Loud;
  f()
}

pub(crate) fn panic_message(p: Box<dyn std::any::Any + Send>) -> String {
  let raw = if let Some(s) = p.downcast_ref::<String>() {
    s.clone()
  } else if let Some(s) = p.downcast_ref::<&str>() {
    s.to_string()
  } else {
    "unknown panic".into()
  };
  // #2008's panics render as "[StyleX] <message>" with ANSI colours; keep the message.
  let stripped = regex::Regex::new(r"\x1b\[[0-9;]*m")
    .unwrap()
    .replace_all(&raw, "")
    .into_owned();
  stripped.trim_start_matches("[StyleX]").trim().to_string()
}

fn line_col(code: &str, offset: u32) -> (usize, usize) {
  let before = &code[..(offset as usize).min(code.len())];
  let line = before.matches('\n').count() + 1;
  let col = before.rsplit('\n').next().unwrap_or("");
  (line, stylex_utils::lone::units(col).count())
}

/// A transform needs at least this much stack left, or it moves to a fresh `RUN_STACK`.
const RUN_RED_ZONE: usize = 256 << 20;
const RUN_STACK: usize = crate::compiler_thread::COMPILER_STACK_SIZE;

/// A finished transform, before it crosses into JS.
pub struct Done {
  pub out: crate::transform::Output,
  pub warnings: Vec<String>,
}

/// Runs one transform with panics captured. `Err` is the message, with
/// `"\u{0}line:column:endLine:endColumn"` appended when the error has a span.
pub fn run(code: &str, opts: &Opts) -> std::result::Result<Done, String> {
  // A transform nested in a callback keeps the outer transform's warnings apart.
  let outer = crate::diagnostics::take_warnings();
  // Rust callers on a small stack get a big one: the parse and the passes recurse per level of
  // nesting (`limits`, `nesting`). The compiler thread already has one, so nothing is mapped there.
  let r = quietly(|| {
    stacker::maybe_grow(RUN_RED_ZONE, RUN_STACK, || {
      std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::transform::transform(code, opts)
      }))
    })
  });
  let warnings = crate::diagnostics::take_warnings();
  for w in outer {
    crate::diagnostics::warn(w);
  }
  match r {
    Ok(Ok(out)) => Ok(Done { out, warnings }),
    Ok(Err(e)) => Err(match e.span {
      Some(crate::diagnostics::NO_FRAME) | None => e.msg,
      Some((a, b)) => {
        let (l1, c1) = line_col(code, a);
        let (l2, c2) = line_col(code, b);
        format!("{}\u{0}{l1}:{c1}:{l2}:{c2}", e.msg)
      },
    }),
    Err(p) => Err(panic_message(p)),
  }
}

/// A `defineConsts` value as Babel's metadata keeps it: booleans, null, numbers, strings, objects
/// and arrays keep their JSON types. NaN and the infinities are tagged (`{"__oxs":"NaN"}`), and
/// js/index.js turns them back into numbers. Other values (undefined, functions) print as strings.
pub fn const_val_json(v: &Val) -> Value {
  match v {
    Val::Num(n) if n.is_nan() => json!({ "__oxs": "NaN" }),
    Val::Num(n) if n.is_infinite() => {
      json!({ "__oxs": if *n > 0.0 { "Infinity" } else { "-Infinity" } })
    },
    Val::Num(n) => json!(n),
    Val::Bool(b) => Value::Bool(*b),
    Val::Null => Value::Null,
    Val::Str(s) => Value::String(s.clone()),
    Val::Arr(a) => Value::Array(a.iter().map(const_val_json).collect()),
    Val::Obj(o) => Value::Object(
      o.iter()
        .map(|(k, x)| (k.clone(), const_val_json(x)))
        .collect(),
    ),
    v => Value::String(v.to_js_string().unwrap_or_default()),
  }
}

/// Babel's metadata rule tuples `[className, {ltr, rtl, ...}, priority]`.
pub fn rules_json(out: &crate::transform::Output) -> Value {
  Value::Array(
    out
      .rules
      .iter()
      .map(|(cls, inj)| {
        let fields = match (&inj.const_key, &inj.const_val) {
          // Babel's key order: constKey, constVal, ltr, rtl.
          (Some(k), Some(v)) => {
            let cv = const_val_json(v);
            json!({"constKey": k, "constVal": cv, "ltr": inj.ltr, "rtl": inj.rtl})
          },
          _ => json!({"ltr": inj.ltr, "rtl": inj.rtl}),
        };
        json!([cls, fields, inj.priority])
      })
      .collect(),
  )
}

/// `rules_json` written straight to text, without building a `Value` tree (the napi hot path).
pub fn rules_text(out: &crate::transform::Output) -> String {
  rules_text_tagged(out).0
}

/// Separators of the packed rules form. Fields never contain them (checked), so no escaping.
const PACK_SEP: char = '\u{0}';
const PACK_NULL: &str = "\u{1}";
const PACK_MARK: char = '\u{2}';

/// The rules as one string js/index.js splits instead of parsing JSON (3x faster there):
/// `\u{2}` then `class \0 ltr \0 rtl \0 priority` per rule, all joined by `\0`, with `\u{1}`
/// for a null rtl. None when a rule has defineConsts fields, a non-finite priority, or text
/// with a separator in it. Those use the JSON form.
pub fn rules_packed(out: &crate::transform::Output) -> Option<String> {
  use std::fmt::Write;
  let clean = |s: &str| !s.bytes().any(|b| b <= 2);
  let mut t = String::with_capacity(
    1 + out
      .rules
      .iter()
      .map(|(c, i)| c.len() + i.ltr.len() + i.rtl.as_ref().map_or(1, String::len) + 12)
      .sum::<usize>(),
  );
  t.push(PACK_MARK);
  for (i, (cls, inj)) in out.rules.iter().enumerate() {
    if inj.const_key.is_some() || inj.const_val.is_some() || !inj.priority.is_finite() {
      return None;
    }
    if !clean(cls) || !clean(&inj.ltr) || !inj.rtl.as_deref().is_none_or(clean) {
      return None;
    }
    if i > 0 {
      t.push(PACK_SEP);
    }
    t.push_str(cls);
    t.push(PACK_SEP);
    t.push_str(&inj.ltr);
    t.push(PACK_SEP);
    t.push_str(inj.rtl.as_deref().unwrap_or(PACK_NULL));
    t.push(PACK_SEP);
    // Shortest round-trip text, so JS `+text` gives the same number JSON.parse would.
    let _ = write!(t, "{}", inj.priority);
  }
  Some(t)
}

/// `rules_text`, and whether it holds a tagged non-finite number.
pub fn rules_text_tagged(out: &crate::transform::Output) -> (String, bool) {
  let mut tagged = false;
  use std::fmt::Write;
  let q = |s: &str| serde_json::to_string(s).unwrap();
  let num = |n: f64| serde_json::to_string(&n).unwrap();
  let mut t = String::with_capacity(64 * out.rules.len() + 2);
  t.push('[');
  for (i, (cls, inj)) in out.rules.iter().enumerate() {
    if i > 0 {
      t.push(',');
    }
    let rtl = inj.rtl.as_deref().map_or_else(|| "null".to_string(), q);
    t.push('[');
    t.push_str(&q(cls));
    t.push_str(",{");
    if let (Some(k), Some(v)) = (&inj.const_key, &inj.const_val) {
      let cv = match v {
        Val::Num(n) if n.is_finite() => num(*n),
        Val::Str(s) => q(s),
        v => {
          let j = const_val_json(v).to_string();
          tagged |= j.contains("\"__oxs\"");
          j
        },
      };
      let _ = write!(t, "\"constKey\":{},\"constVal\":{cv},", q(k));
    }
    let _ = write!(
      t,
      "\"ltr\":{},\"rtl\":{rtl}}},{}]",
      q(&inj.ltr),
      num(inj.priority)
    );
  }
  t.push(']');
  (t, tagged)
}

/// The pure Rust entry point: code and options JSON in, `{code, map, metadata, warnings}` out.
pub fn transform_json(code: &str, options: &Value) -> std::result::Result<Value, String> {
  let opts = Opts::from_json(options);
  let done = run(code, &opts)?;
  let map: Value = done
    .out
    .map
    .as_deref()
    .and_then(|m| serde_json::from_str(m).ok())
    .unwrap_or(Value::Null);
  Ok(json!({
    "code": done.out.code,
    "map": map,
    "metadata": {"stylex": rules_json(&done.out)},
    "warnings": done.warnings,
  }))
}

#[napi(js_name = "transformSync")]
pub fn transform_sync(env: Env, code: String, options: Value) -> Result<Value> {
  use crate::compiler_thread::{Outcome, Work, run_on_compiler_thread};
  match run_on_compiler_thread(&env, Work::Json { code, options }, None)? {
    Outcome::Json(v) => Ok(v),
    Outcome::Output(_) => Err(Error::new(
      Status::GenericFailure,
      "unexpected transform output",
    )),
  }
}

/// Runs a transform with the lone surrogate mode (`stylex_utils::lone`) set for it: on when the
/// input or the options have lone surrogates. Folding can turn it on too. It must not meet
/// characters already in the mapped range. Also returns whether the output strings hold mapped
/// lone surrogates.
pub fn run_lone(
  code: &str,
  opts: &Opts,
  lone: bool,
  mapped: bool,
) -> (std::result::Result<Done, String>, bool) {
  let prev_lone = stylex_utils::lone::set(lone);
  let prev_mapped = MAPPED_INPUT.with(|c| c.replace(mapped));
  let r = run(code, opts);
  let lone = stylex_utils::lone::set(prev_lone);
  let r = if lone && MAPPED_INPUT.with(|c| c.replace(prev_mapped)) {
    Err(
      "oxs cannot compile a file that has both lone surrogates and characters in \
       U+10F800..U+10FFFF"
        .to_string(),
    )
  } else {
    MAPPED_INPUT.with(|c| c.set(prev_mapped));
    r
  };
  (r, lone)
}

/// The napi output of a finished transform of `code`.
pub fn output_of(code: &str, done: Done, lone: bool) -> TransformOutput {
  let mut clock = crate::stages::Clock::start();
  let (rules, tagged) = if done.out.rules.is_empty() {
    ("[]".to_string(), false)
  } else {
    match rules_packed(&done.out) {
      Some(p) => (p, false),
      None => rules_text_tagged(&done.out),
    }
  };
  clock.lap(crate::stages::RULES_OUT);
  TransformOutput {
    lone,
    code: (done.out.code != code).then_some(done.out.code),
    map: done.out.map,
    rules,
    tagged,
    warnings: done.warnings,
    generated: (!done.out.generated.is_empty()).then(|| {
      done
        .out
        .generated
        .iter()
        .flat_map(|&(a, b)| [a, b])
        .collect()
    }),
  }
}

/// What `Compiler.transform` returns. `rules` is the metadata as JSON text (one `JSON.parse` in
/// JS beats building the nested objects through napi), `map` is source map JSON text.
#[napi(object)]
pub struct TransformOutput {
  /// Strings hold mapped lone surrogates (`stylex_utils::lone`). js/index.js maps them back.
  pub lone: bool,
  /// The output code, or None when it equals the input (js/index.js reuses the input string,
  /// which saves a UTF-8 decode and a copy for files without StyleX).
  pub code: Option<String>,
  pub map: Option<String>,
  pub rules: String,
  /// True when `rules` holds tagged non-finite numbers (`const_val_json`), so js/index.js
  /// knows when to parse with a reviver without searching the text.
  pub tagged: bool,
  pub warnings: Vec<String>,
  /// Output byte ranges [start, end, start, end, ...] of text that replaced a source span
  /// (emit). js/babel.js reads them. None when there are none.
  pub generated: Option<Vec<u32>>,
}

/// A JS string as UTF-8. napi's own UTF-8 read scans the string twice in V8 (length, then
/// encode) and V8's encoder is slow for two-byte strings (any non-Latin-1 character). Reading
/// UTF-16 is a plain copy, and encoding_rs converts with SIMD. Lone surrogates are mapped
/// (`stylex_utils::lone`). The flags say whether there were any, and whether the string already
/// held characters in the mapped range.
fn utf8_of(s: JsString<'_>) -> Result<(String, bool, bool)> {
  let units = s.into_utf16()?;
  let all = units.as_slice();
  // `as_slice` keeps the NUL terminator napi wrote.
  let src = &all[..all.len().saturating_sub(1)];
  if encoding_rs::mem::utf16_valid_up_to(src) != src.len() {
    let prev = stylex_utils::lone::set(false);
    let text = stylex_utils::lone::from_units(src);
    stylex_utils::lone::set(prev);
    // U+10F800..U+10FFFF are the pairs that start with 0xDBFE or 0xDBFF.
    let mapped = src
      .windows(2)
      .any(|w| matches!(w[0], 0xDBFE | 0xDBFF) && (0xDC00..=0xDFFF).contains(&w[1]));
    return Ok((text, true, mapped));
  }
  let mut out = vec![0u8; src.len() * 3];
  let n = encoding_rs::mem::convert_utf16_to_utf8(src, &mut out);
  out.truncate(n);
  // SAFETY: convert_utf16_to_utf8 writes valid UTF-8 (unpaired surrogates become U+FFFD).
  let text = unsafe { String::from_utf8_unchecked(out) };
  let mapped = stylex_utils::lone::has_mapped_range(&text);
  Ok((text, false, mapped))
}

/// One compiler per options object. Options are parsed once per compiler thread.
#[napi]
pub struct Compiler {
  id: u64,
  options: Arc<Value>,
  /// Option strings (env values) hold lone surrogates, mapped by js/options.js.
  lone: bool,
  /// Option strings hold characters in the mapped range.
  mapped: bool,
}

static NEXT_COMPILER: AtomicU64 = AtomicU64::new(1);

#[napi]
impl Compiler {
  /// `options` is the JSON text of the normalized options (`js/options.js`).
  #[napi(constructor)]
  pub fn new(options: String) -> Result<Self> {
    let v: Value =
      serde_json::from_str(&options).map_err(|e| Error::new(Status::InvalidArg, e.to_string()))?;
    let flag = |k: &str| v.get(k) == Some(&Value::Bool(true));
    Ok(Compiler {
      id: NEXT_COMPILER.fetch_add(1, Ordering::Relaxed),
      lone: flag("__oxsLone"),
      mapped: flag("__oxsMapped"),
      options: Arc::new(v),
    })
  }

  /// Compiles one file on this JS thread's compiler thread (`compiler_thread`). `call_js` is
  /// `callJs(id, argsJson) -> resultJson`, or undefined. `syntax_hint` is a file name that only
  /// picks the parser dialect of an unnamed file. `prefix` replaces the options'
  /// `classNamePrefix` for this file (js/index.js shares one compiler between options that
  /// differ only there).
  #[napi]
  pub fn transform(
    &self,
    env: Env,
    code: JsString<'_>,
    filename: Option<String>,
    call_js: Option<Function<'_, FnArgs<(u32, String)>, String>>,
    syntax_hint: Option<String>,
    input_source_map: Option<String>,
    prefix: Option<String>,
  ) -> Result<TransformOutput> {
    use crate::compiler_thread::{Outcome, Work, ensure_js_stack, run_on_compiler_thread};
    ensure_js_stack()?;
    let mut clock = crate::stages::Clock::start();
    let (code, source_lone, source_mapped) = utf8_of(code)?;
    clock.lap(crate::stages::NAPI_IN);
    let work = Work::Transform {
      compiler: self.id,
      prefix,
      options: self.options.clone(),
      code,
      filename,
      syntax_hint,
      input_source_map,
      lone: self.lone || source_lone,
      mapped: self.mapped || source_mapped,
    };
    match run_on_compiler_thread(&env, work, call_js.map(|f| f.value().value))? {
      Outcome::Output(o) => Ok(o),
      Outcome::Json(_) => Err(Error::new(
        Status::GenericFailure,
        "unexpected transform output",
      )),
    }
  }
}

impl Drop for Compiler {
  fn drop(&mut self) {
    crate::compiler_thread::forget(self.id);
  }
}

/// Every built-in the evaluator may call (`String.prototype.isWellFormed`, `Math.f16round`,
/// ...). js/index.js reports the ones its Node lacks with `setMissingBuiltins` at load.
#[napi(js_name = "builtinNames")]
pub fn builtin_names() -> Vec<String> {
  crate::builtins::builtin_names()
}

#[napi(js_name = "setMissingBuiltins")]
pub fn set_missing_builtins(names: Vec<String>) {
  crate::builtins::set_missing_builtins(names);
}

/// The `Math` calls js/index.js runs at load, flat: name, x, y, name, x, y, ...
#[napi(js_name = "mathProbes")]
pub fn math_probes() -> Vec<Value> {
  crate::builtins::MATH_PROBES
    .iter()
    .flat_map(|&(f, x, y)| [json!(f), json!(x), json!(y)])
    .collect()
}

/// Whether this Node's answers on `mathProbes` are the fdlibm ports' answers.
#[napi(js_name = "mathResultsMatch")]
pub fn math_results_match(results: Vec<f64>) -> bool {
  crate::builtins::math_results_match(&results)
}

/// Whether Math calls fold with this Node (`builtins::host_math`).
#[napi(js_name = "setMathViaHost")]
pub fn set_math_via_host(on: bool) {
  crate::builtins::set_math_via_host(on);
}

/// Whether `**` folds with this Node's own `Math.pow` (`pow::set_via_host`).
#[napi(js_name = "setPowViaHost")]
pub fn set_pow_via_host(on: bool) {
  crate::pow::set_via_host(on);
}

/// Whether code frames in errors are colored (`code_frame::set_colors`). js/index.js calls it
/// before a transform when Babel's rule gives a different answer than before.
#[napi(js_name = "setCodeFrameColors")]
pub fn set_code_frame_colors(on: bool) {
  crate::code_frame::set_colors(on);
}

/// Runs a function from the compiled file that a JS callback calls (`eval::call_closure`).
/// `args` and the result are bridge JSON. `call_js` serves the env functions it calls.
#[napi(js_name = "callClosure")]
pub fn call_closure(
  env: Env,
  owner: u32,
  idx: u32,
  args: String,
  call_js: Option<Function<'_, FnArgs<(u32, String)>, String>>,
) -> Result<String> {
  use crate::compiler_thread::{Outcome, Work, run_on_compiler_thread};
  let work = Work::Closure { owner, idx, args };
  match run_on_compiler_thread(&env, work, call_js.map(|f| f.value().value))? {
    Outcome::Json(v) => {
      let text = v.to_string();
      Ok(if stylex_utils::lone::is_on() {
        escape_lone(&text)
      } else {
        text
      })
    },
    Outcome::Output(_) => Err(Error::new(
      Status::GenericFailure,
      "unexpected transform output",
    )),
  }
}

/// The inputs js/index.js runs `Math.pow` on at load (`crate::pow`), flat: x0, y0, x1, ...
#[napi(js_name = "powProbes")]
pub fn pow_probes() -> Vec<f64> {
  crate::pow::PROBES
    .iter()
    .flat_map(|&(x, y)| [x, y])
    .collect()
}

/// `Math.pow` on `powProbes`. Picks the `pow` build folding uses. Returns its number.
#[napi(js_name = "setPowResults")]
pub fn set_pow_results(results: Vec<f64>) -> u32 {
  u32::from(crate::pow::set_host_results(&results))
}

/// Per-stage timing for the benchmark (stages.rs). `on` turns it on and clears the totals, or
/// turns it off. Returns the totals so far in microseconds, by stage name.
#[napi(js_name = "stageTimes")]
pub fn stage_times(on: bool) -> Value {
  Value::Object(
    crate::stages::set(on)
      .into_iter()
      .map(|(k, v)| (k.to_string(), serde_json::json!(v)))
      .collect(),
  )
}

#[napi(js_name = "processStylexRules")]
/// `lone`: rule strings hold mapped lone surrogates (js/index.js, `stylex_utils::lone`).
pub fn process_rules(rules: String, config: Value, lone: Option<bool>) -> Result<String> {
  let prev = stylex_utils::lone::set(lone == Some(true));
  let r = process_rules_in(rules, config);
  stylex_utils::lone::set(prev);
  r
}

fn process_rules_in(rules: String, config: Value) -> Result<String> {
  let invalid = |e: String| Error::new(Status::InvalidArg, e);
  let rules: Vec<RuleEntry> = serde_json::from_str(&rules).map_err(|e| invalid(e.to_string()))?;
  let config = if config.is_null() {
    ProcessStylexRulesConfig::default()
  } else if let Some(b) = config.as_bool() {
    ProcessStylexRulesConfig {
      use_layers: UseLayers::Bool(b),
      ..Default::default()
    }
  } else {
    serde_json::from_value(config).map_err(|e| invalid(e.to_string()))?
  };
  stylesheet::process_stylex_rules_checked(&rules, Some(&config)).map_err(invalid)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn rules_text_matches_rules_json() {
    let code = "import * as stylex from '@stylexjs/stylex';\n\
      export const c = stylex.defineConsts({ a: 1, b: 'x' });\n\
      export const s = stylex.create({ r: { color: 'red', marginInlineStart: 4 } });";
    let opts = Opts::from_json(&json!({"filename": "/a/c.stylex.js",
      "unstable_moduleResolution": {"type": "haste"}}));
    let done = run(code, &opts).unwrap();
    let a: Value = serde_json::from_str(&rules_text(&done.out)).unwrap();
    assert_eq!(a, rules_json(&done.out));
    assert!(!done.out.rules.is_empty());
  }

  #[test]
  fn const_vals_keep_json_types() {
    // Babel's metadata keeps defineConsts values as they are (repro defineconsts-constval-types).
    let code = "import * as stylex from '@stylexjs/stylex';\n\
      export const c = stylex.defineConsts({ t: true, f: false, n: null, o: { a: 1, b: [true, 'x'] }, \
      l: [1, 'two'], s: 'str', x: 1.5, nan: NaN, inf: -Infinity });";
    let opts = Opts::from_json(&json!({"filename": "/a/c.stylex.js",
      "unstable_moduleResolution": {"type": "haste"}}));
    let done = run(code, &opts).unwrap();
    let text: Value = serde_json::from_str(&rules_text(&done.out)).unwrap();
    assert_eq!(text, rules_json(&done.out));
    let vals: Vec<Value> = text
      .as_array()
      .unwrap()
      .iter()
      .map(|r| r[1]["constVal"].clone())
      .collect();
    assert_eq!(
      vals,
      vec![
        json!(true),
        json!(false),
        Value::Null,
        json!({"a": 1.0, "b": [true, "x"]}),
        json!([1.0, "two"]),
        json!("str"),
        json!(1.5),
        json!({"__oxs": "NaN"}),
        json!({"__oxs": "-Infinity"}),
      ]
    );
  }

  /// `Opts::set_prefix` (a per-file `prefix` in Compiler.transform) compiles like options parsed
  /// with that prefix, and puts the old one back.
  #[test]
  fn with_prefix_matches_parsed_options() {
    let code = "import * as stylex from '@stylexjs/stylex';\n\
      export const v = stylex.defineVars({ c: 'red' });\n\
      export const m = stylex.defineMarker();\n\
      export const k = stylex.keyframes({ from: { opacity: 0 } });\n\
      export const s = stylex.create({ r: { color: v.c, animationName: k, \
      opacity: { default: 1, [stylex.when.ancestor(':hover', m)]: 0.5 } } });";
    let base = json!({"filename": "/a/t.stylex.js", "dev": true,
      "unstable_moduleResolution": {"type": "haste"}});
    let mut q = base.clone();
    q["classNamePrefix"] = json!("q");
    let parsed = run(code, &Opts::from_json(&q)).unwrap();
    let mut opts = Opts::from_json(&base);
    let old = opts.set_prefix("q".to_string());
    let derived = run(code, &opts).unwrap();
    assert_eq!(parsed.out.code, derived.out.code);
    assert_eq!(rules_json(&parsed.out), rules_json(&derived.out));
    opts.set_prefix(old);
    assert_eq!(
      run(code, &opts).unwrap().out.code,
      run(code, &Opts::from_json(&base)).unwrap().out.code
    );
    assert_ne!(
      parsed.out.code,
      run(code, &Opts::from_json(&base)).unwrap().out.code
    );
  }

  #[test]
  fn packed_rules_match_json() {
    let code = "import * as stylex from '@stylexjs/stylex';\n\
      export const s = stylex.create({ r: { color: 'red', marginInlineStart: 4, ':hover': { color: 'blue' } } });";
    let opts = Opts::from_json(&json!({"filename": "/a/c.js"}));
    let done = run(code, &opts).unwrap();
    let packed = rules_packed(&done.out).unwrap();
    let body = packed.strip_prefix(PACK_MARK).unwrap();
    let fields: Vec<&str> = body.split(PACK_SEP).collect();
    let json = rules_json(&done.out);
    let rules = json.as_array().unwrap();
    assert_eq!(fields.len(), rules.len() * 4);
    for (i, r) in rules.iter().enumerate() {
      let f = &fields[i * 4..i * 4 + 4];
      assert_eq!(r[0], json!(f[0]));
      assert_eq!(r[1]["ltr"], json!(f[1]));
      assert_eq!(
        r[1]["rtl"],
        if f[2] == PACK_NULL {
          Value::Null
        } else {
          json!(f[2])
        }
      );
      assert_eq!(r[2].as_f64().unwrap(), f[3].parse::<f64>().unwrap());
    }
  }

  #[test]
  fn no_caller_means_no_callbacks() {
    let mut opts = Opts::from_json(&json!({"debugFilePath": {"__oxsFn": 0}}));
    assert_eq!(opts.debug_file_path_fn, Some(0));
    assert_eq!(debug_file_path(&opts, "/b.js"), None);
    opts.debug_file_path_fn = None;
    assert_eq!(resolve_file(&opts, "./a.stylex", "/b.js"), None);
  }

  #[test]
  fn callbacks_go_through_call_js() {
    let opts = Opts::from_json(&json!({
      "debugFilePath": {"__oxsFn": 2},
      "unstable_moduleResolution": {
        "type": "custom",
        "filePathResolver": {"__oxsFn": 0},
        "getCanonicalFilePath": {"__oxsFn": 1},
      },
    }));
    let caller = |id: u32, args: &[Val]| -> std::result::Result<Val, String> {
      match (id, args) {
        (0, [Val::Str(p), _]) if p == "./a.stylex" => Ok(Val::Str("/abs/a.stylex.js".into())),
        (0, _) => Ok(Val::Undefined),
        (1, [Val::Str(p)]) => Ok(Val::Str(format!("canon:{p}"))),
        (2, _) => Ok(Val::Str("short".into())),
        _ => Err("boom".into()),
      }
    };
    crate::eval::with_js_caller(&caller, || {
      assert_eq!(
        resolve_file(&opts, "./a.stylex", "/b.js"),
        Some(Resolved::File("/abs/a.stylex.js".into()))
      );
      assert_eq!(
        resolve_file(&opts, "./c.stylex", "/b.js"),
        Some(Resolved::NotFound)
      );
      assert_eq!(canonical_path(&opts, "/x"), Some("canon:/x".into()));
      assert_eq!(debug_file_path(&opts, "/b.js"), Some("short".into()));
    });
    assert_eq!(resolve_file(&opts, "./a.stylex", "/b.js"), None);
  }
}
