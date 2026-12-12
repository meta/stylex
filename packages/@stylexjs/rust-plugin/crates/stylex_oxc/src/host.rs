//! The host boundary: napi entry points, JS callbacks, panic capture, error transport.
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

/// The arguments of a JS callback as `callJs` takes them.
pub fn encode_args(args: &[Val]) -> String {
  let args = Value::Array(args.iter().map(Val::to_bridge_json).collect()).to_string();
  if stylex_css::utils::lone::is_on() {
    escape_lone(&args)
  } else {
    args
  }
}

/// Reads the reply of `callJs(id, argsJson) -> resultJson`. A thrown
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
  // js/main.js wraps a result whose strings needed `lone` mapping or hold its range.
  if let Some(m) = j.as_object()
    && let Some(v) = m.get("__oxsStrings")
  {
    if m.get("lone") == Some(&Value::Bool(true)) {
      stylex_css::utils::lone::set(true);
    }
    if m.get("mapped") == Some(&Value::Bool(true)) {
      MAPPED_INPUT.with(|c| c.set(true));
    }
    return Ok(crate::value::from_bridge_json(v));
  }
  Ok(crate::value::from_bridge_json(&j))
}

thread_local! {
  /// The transform's input holds characters in `stylex_css::utils::lone`'s range.
  static MAPPED_INPUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// JSON text with each mapped lone surrogate written as a `\uXXXX` escape, which JSON.parse
/// turns back into the code unit.
fn escape_lone(json: &str) -> String {
  use std::fmt::Write;
  let mut out = String::with_capacity(json.len());
  for c in json.chars() {
    match stylex_css::utils::lone::unit(c) {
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
  // Core panics render as "[StyleX] <message>"; keep the message.
  raw.trim_start_matches("[StyleX]").trim().to_string()
}

fn line_col(code: &str, offset: u32) -> (usize, usize) {
  crate::code_frame::line_col(code, offset as usize)
}

/// A transform needs at least this much stack left, or it moves to a fresh `RUN_STACK`.
const RUN_RED_ZONE: usize = 256 << 20;
const RUN_STACK: usize = crate::compiler_thread::COMPILER_STACK_SIZE;

/// A finished transform, before it crosses into JS.
pub struct Done {
  pub out: crate::transform::Output,
  pub warnings: Vec<String>,
}

/// The error of a transform that needs a host callback it was not given. js/main.js always
/// passes one; Rust callers without one get this.
pub const NEEDS_HOST: &str = "\u{0}needs-host";

/// Runs one transform with panics captured. `Err` is the message, with
/// `"\u{0}line:column:endLine:endColumn"` appended when the error has a span. A syntax error
/// in a file read for cross-file parsing ends in `"\u{0}parse:line:column:index"` instead, its
/// position in that file.
pub fn run(code: &str, opts: &Opts) -> std::result::Result<Done, String> {
  // A transform nested in a callback keeps the outer transform's warnings apart.
  let outer = crate::diagnostics::take_warnings();
  let outer_wanted = crate::builtins::take_host_wanted();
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
  // A string method needed the host and there was no callback.
  if crate::builtins::take_host_wanted() {
    if outer_wanted {
      crate::builtins::set_host_wanted();
    }
    return Err(NEEDS_HOST.to_string());
  }
  if outer_wanted {
    crate::builtins::set_host_wanted();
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
/// js/main.js turns them back into numbers. Other values (undefined, functions) print as strings.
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

#[cfg(test)]
fn rules_text(out: &crate::transform::Output) -> String {
  rules_text_tagged(out).0
}

/// Separators of the packed rules form. Fields never contain them (checked), so no escaping.
const PACK_SEP: char = '\u{0}';
const PACK_NULL: &str = "\u{1}";
const PACK_MARK: char = '\u{2}';

/// The rules as one string js/main.js splits instead of parsing JSON (3x faster there):
/// `\u{2}` then `class \0 ltr \0 rtl \0 priority` per rule, all joined by `\0`, with `\u{1}`
/// for a null rtl. None when a rule has defineConsts fields, a non-finite priority, or text
/// with a separator in it. Those use the JSON form.
pub fn rules_packed(out: &crate::transform::Output) -> Option<String> {
  use std::fmt::Write;
  let clean = |s: &str| memchr::memchr3(0, 1, 2, s.as_bytes()).is_none();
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
    // Shortest round-trip text, so JS `+text` gives the same number JSON.parse would. Whole
    // priorities (most of them) print as integers, which is the same text, without the float
    // formatter.
    let p = inj.priority;
    if p.fract() == 0.0 && p.abs() < 1e15 && !(p == 0.0 && p.is_sign_negative()) {
      let _ = write!(t, "{}", p as i64);
    } else {
      let _ = write!(t, "{p}");
    }
  }
  Some(t)
}

/// `rules_json` written straight to text, without building a `Value` tree, and whether it holds
/// a tagged non-finite number.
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

/// Runs a transform with the lone surrogate mode (`stylex_css::utils::lone`) set for it: on when the
/// input or the options have lone surrogates. Folding can turn it on too. It must not meet
/// characters already in the mapped range. Also returns whether the output strings hold mapped
/// lone surrogates.
pub fn run_lone(
  code: &str,
  opts: &Opts,
  lone: bool,
  mapped: bool,
) -> (std::result::Result<Done, String>, bool) {
  let prev_lone = stylex_css::utils::lone::set(lone);
  let prev_mapped = MAPPED_INPUT.with(|c| c.replace(mapped));
  let r = run(code, opts);
  let lone = stylex_css::utils::lone::set(prev_lone);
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
    edits: done.out.edits.as_ref().map(|edits| {
      let mut flat = Vec::with_capacity(edits.len() * 3);
      for ed in edits {
        flat.extend([ed.start, ed.end, ed.reused.len() as u32]);
        for &(o, from, n) in &ed.reused {
          flat.extend([o, from, n]);
        }
      }
      flat
    }),
    edit_texts: done
      .out
      .edits
      .map(|edits| edits.into_iter().map(|ed| ed.text).collect()),
  }
}

/// What `Compiler.transform` returns. `rules` is the metadata as JSON text (one `JSON.parse` in
/// JS beats building the nested objects through napi), `map` is source map JSON text.
#[napi(object)]
pub struct TransformOutput {
  /// Strings hold mapped lone surrogates (`stylex_css::utils::lone`). js/main.js maps them back.
  pub lone: bool,
  /// The output code, or None when it equals the input (js/main.js reuses the input string,
  /// which saves a UTF-8 decode and a copy for files without StyleX).
  pub code: Option<String>,
  pub map: Option<String>,
  pub rules: String,
  /// True when `rules` holds tagged non-finite numbers (`const_val_json`), so js/main.js
  /// knows when to parse with a reviver without searching the text.
  pub tagged: bool,
  pub warnings: Vec<String>,
  /// The edits for js/babel.js (`Opts::edits`): [start, end, reused count, (text offset,
  /// source offset, length) per reused run, ...] in UTF-8 bytes of the source. None when not
  /// asked for or when they cannot be placed in the source (lowered Flow text).
  pub edits: Option<Vec<u32>>,
  /// The replacement text of each edit.
  pub edit_texts: Option<Vec<String>>,
}

/// A JS string as UTF-8. Text with U+FFFD is read as UTF-16, so lone surrogates are mapped
/// (`stylex_css::utils::lone`). The flags say whether there were any, and whether the string already
/// held characters in the mapped range.
fn utf8_of(s: JsString<'_>) -> Result<(String, bool, bool)> {
  // V8's own UTF-8 writer is fast for one-byte strings, which most source files are. It writes
  // U+FFFD for a lone surrogate, so text without U+FFFD had none and is exact. Text with one
  // (a lone surrogate or a real U+FFFD) takes the UTF-16 path below.
  if let Some(text) = utf8_direct(&s)? {
    let mapped = stylex_css::utils::lone::has_mapped_range(&text);
    return Ok((text, false, mapped));
  }
  let units = s.into_utf16()?;
  let all = units.as_slice();
  // `as_slice` keeps the NUL terminator napi wrote.
  let src = &all[..all.len().saturating_sub(1)];
  let Ok(text) = String::from_utf16(src) else {
    let prev = stylex_css::utils::lone::set(false);
    let text = stylex_css::utils::lone::from_units(src);
    stylex_css::utils::lone::set(prev);
    // U+10F800..U+10FFFF are the pairs that start with 0xDBFE or 0xDBFF.
    let mapped = src
      .windows(2)
      .any(|w| matches!(w[0], 0xDBFE | 0xDBFF) && (0xDC00..=0xDFFF).contains(&w[1]));
    return Ok((text, true, mapped));
  };
  let mapped = stylex_css::utils::lone::has_mapped_range(&text);
  Ok((text, false, mapped))
}

/// The string through napi's UTF-8 read, or `None` when the result holds U+FFFD.
fn utf8_direct(s: &JsString<'_>) -> Result<Option<String>> {
  let v = s.value();
  // A UTF-16 unit takes at most 3 UTF-8 bytes, so a buffer of 3 bytes a unit always fits, and
  // V8 then writes without first measuring the UTF-8 length (a pass over the whole string). The
  // unit count is the string's length, read without a pass.
  let mut units = 0usize;
  // SAFETY: a length query with no buffer.
  check(unsafe {
    napi::sys::napi_get_value_string_utf16(v.env, v.value, std::ptr::null_mut(), 0, &mut units)
  })?;
  let len = units.saturating_mul(3);
  let mut buf: Vec<u8> = Vec::with_capacity(len + 1);
  let mut written = 0usize;
  // SAFETY: the buffer holds `len + 1` bytes; napi writes at most that many, NUL included,
  // and reports the bytes written before the NUL.
  check(unsafe {
    napi::sys::napi_get_value_string_utf8(
      v.env,
      v.value,
      buf.as_mut_ptr().cast(),
      len + 1,
      &mut written,
    )
  })?;
  // SAFETY: napi initialized `written` bytes.
  unsafe { buf.set_len(written.min(len)) };
  // An encoded surrogate (ED A0..ED BF) would mean a Node that does not replace lone ones: the
  // UTF-16 path handles that too.
  let surrogate = memchr::memchr_iter(0xED, &buf)
    .any(|i| buf.get(i + 1).is_some_and(|b| (0xA0..=0xBF).contains(b)));
  if surrogate || memchr::memmem::find(&buf, "\u{FFFD}".as_bytes()).is_some() {
    return Ok(None);
  }
  // SAFETY: V8 writes valid UTF-8 (lone surrogates as U+FFFD, checked above).
  Ok(Some(unsafe { String::from_utf8_unchecked(buf) }))
}

fn check(status: napi::sys::napi_status) -> Result<()> {
  if status == napi::sys::Status::napi_ok {
    Ok(())
  } else {
    Err(Error::new(
      Status::StringExpected,
      "could not read the input string",
    ))
  }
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
  /// `classNamePrefix` for this file (js/main.js shares one compiler between options that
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
    line_map: Option<Vec<u32>>,
    host_parsed: Option<bool>,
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
      line_map,
      host_parsed: host_parsed.unwrap_or(false),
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

/// Finds the built-ins the evaluator may call (`builtins::builtin_groups`) that this Node lacks
/// (`String.prototype.isWellFormed` on Node 18, `Math.f16round` before Node 24) and records them
/// (`builtins::set_missing_builtins`). js/main.js calls it at load. A name is there when every
/// step of its path from the global object is there and the last one is a function, as the JS
/// check `typeof globalThis.String.prototype.at === 'function'`.
#[napi(js_name = "checkBuiltins")]
pub fn check_builtins(env: Env) -> Result<()> {
  use napi::sys;
  let raw = env.raw();
  // SAFETY (every napi call below): plain calls on this call's env, on the JS thread, with
  // values of this call's handle scope.
  let get = |v: sys::napi_value, name: &str| -> Option<sys::napi_value> {
    let mut kind = 0;
    unsafe { sys::napi_typeof(raw, v, &mut kind) };
    if kind == sys::ValueType::napi_undefined || kind == sys::ValueType::napi_null {
      return None;
    }
    let key = std::ffi::CString::new(name).ok()?;
    let mut out = std::ptr::null_mut();
    let status = unsafe { sys::napi_get_named_property(raw, v, key.as_ptr(), &mut out) };
    (status == sys::Status::napi_ok).then_some(out)
  };
  let mut global = std::ptr::null_mut();
  if unsafe { sys::napi_get_global(raw, &mut global) } != sys::Status::napi_ok {
    return Err(Error::new(Status::GenericFailure, "no global object"));
  }
  let mut missing = vec![];
  for (owner, methods) in crate::builtins::builtin_groups() {
    let obj = owner.split('.').try_fold(global, &get);
    for m in methods {
      let is_fn = obj.and_then(|o| get(o, m)).is_some_and(|f| {
        let mut kind = 0;
        let status = unsafe { sys::napi_typeof(raw, f, &mut kind) };
        status == sys::Status::napi_ok && kind == sys::ValueType::napi_function
      });
      if !is_fn {
        missing.push(format!("{owner}.{m}"));
      }
    }
  }
  crate::builtins::set_missing_builtins(missing);
  Ok(())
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
      Ok(if stylex_css::utils::lone::is_on() {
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

/// V8 code cache bytes of the package's JS for `key` (`code_cache`), or undefined.
/// The buffers are V8-owned copies: an external buffer here costs a garbage collection at
/// startup.
#[napi(js_name = "codeCacheRead")]
pub fn code_cache_read<'env>(
  env: &'env Env,
  dir: String,
  uid: Option<u32>,
  key: String,
) -> Result<Option<Vec<napi::bindgen_prelude::BufferSlice<'env>>>> {
  crate::code_cache::read(&dir, uid, &key)
    .map(|v| {
      v.iter()
        .map(|b| napi::bindgen_prelude::BufferSlice::copy_from(env, b))
        .collect()
    })
    .transpose()
}

/// Stores V8 code cache bytes for `key` (`code_cache`). Failures are ignored.
#[napi(js_name = "codeCacheWrite")]
pub fn code_cache_write(
  dir: String,
  uid: Option<u32>,
  key: String,
  blobs: Vec<napi::bindgen_prelude::Buffer>,
) {
  let blobs: Vec<&[u8]> = blobs.iter().map(|b| &b[..]).collect();
  crate::code_cache::write(&dir, uid, &key, &blobs);
}

#[napi(js_name = "processStylexRules")]
/// `lone`: rule strings hold mapped lone surrogates (js/main.js, `stylex_css::utils::lone`).
pub fn process_rules(rules: String, config: Value, lone: Option<bool>) -> Result<String> {
  let prev = stylex_css::utils::lone::set(lone == Some(true));
  let r = process_rules_in(rules, config);
  stylex_css::utils::lone::set(prev);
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
  fn a_nested_run_keeps_the_outer_warnings() {
    crate::diagnostics::warn("outer");
    let opts = Opts::from_json(&json!({"filename": "/a/x.js"}));
    run("export const x = 1;", &opts).unwrap();
    assert_eq!(
      crate::diagnostics::take_warnings(),
      vec!["outer".to_string()]
    );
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
}
