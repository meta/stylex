//! The host boundary: napi entry points, JS callbacks, panic capture, error transport.
//! `callJs` is passed only when the options hold functions. Without it the hooks return `None`.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use napi::bindgen_prelude::{FnArgs, Function};
use napi::{Env, Error, JsString, JsValue, Result, Status};
use napi_derive::napi;
use serde_json::Value;

use stylex_compiler::host::{Done, rules_packed, rules_text_tagged, run};
pub use stylex_compiler::host::{panic_message, quietly, transform_json};
use stylex_compiler::options::Opts;
use stylex_compiler::stylesheet::{self, ProcessStylexRulesConfig, RuleEntry, UseLayers};
use stylex_compiler::value::Val;

// Small allocations dominate a transform; mimalloc makes them cheaper than glibc's malloc.
#[cfg(all(feature = "mimalloc", not(test)))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// The arguments of a JS callback as `callJs` takes them.
pub fn encode_args(args: &[Val]) -> String {
  encode_json(Value::Array(args.iter().map(Val::to_bridge_json).collect()))
}

/// Serialize on the compiler thread, where the current transform's surrogate mode lives.
pub(crate) fn encode_json(value: Value) -> String {
  let args = value.to_string();
  if stylex_css::utils::lone::is_on() {
    escape_lone(&args)
  } else {
    args
  }
}

/// Reads the reply of `callJs`. A thrown callback replies `{"__oxsErr": message}`.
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
    return Ok(stylex_compiler::value::from_bridge_json(v));
  }
  Ok(stylex_compiler::value::from_bridge_json(&j))
}

thread_local! {
  /// The transform's input holds characters in `stylex_css::utils::lone`'s range.
  static MAPPED_INPUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// JSON text with mapped lone surrogates as `\uXXXX` escapes, which JSON.parse turns back.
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

/// Runs a transform with lone surrogate mode on when the input or options have lone surrogates.
/// It must not meet characters already in the mapped range.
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
  let mut clock = stylex_compiler::stages::Clock::start();
  let (rules, tagged) = if done.out.rules.is_empty() {
    ("[]".to_string(), false)
  } else {
    match rules_packed(&done.out) {
      Some(p) => (p, false),
      None => rules_text_tagged(&done.out),
    }
  };
  clock.lap(stylex_compiler::stages::RULES_OUT);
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

/// What `Compiler.transform` returns. `rules` is metadata JSON text, `map` is source map JSON.
#[napi(object)]
pub struct TransformOutput {
  /// Strings hold mapped lone surrogates (`stylex_css::utils::lone`). js/main.js maps them back.
  pub lone: bool,
  /// The output code, or None when unchanged (js/main.js reuses the input string).
  pub code: Option<String>,
  pub map: Option<String>,
  pub rules: String,
  /// `rules` holds tagged non-finite numbers (`const_val_json`), so js/main.js needs a reviver.
  pub tagged: bool,
  pub warnings: Vec<String>,
  /// The edits for js/babel.js as [start, end, reused count, reused runs...] in source bytes.
  /// None when not asked for or not placeable in the source.
  pub edits: Option<Vec<u32>>,
  /// The replacement text of each edit.
  pub edit_texts: Option<Vec<String>>,
}

/// A JS string as UTF-8, with lone surrogates mapped and flags for what it held.
fn utf8_of(s: JsString<'_>) -> Result<(String, bool, bool)> {
  // V8 writes U+FFFD for a lone surrogate, so text without U+FFFD is exact.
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
  // 3 bytes per UTF-16 unit always fits, so V8 skips measuring the UTF-8 length first.
  let mut units = 0usize;
  // SAFETY: a length query with no buffer.
  check(unsafe {
    napi::sys::napi_get_value_string_utf16(v.env, v.value, std::ptr::null_mut(), 0, &mut units)
  })?;
  let len = units.saturating_mul(3);
  let mut buf: Vec<u8> = Vec::with_capacity(len + 1);
  let mut written = 0usize;
  // SAFETY: the buffer holds `len + 1` bytes and napi writes at most that many, NUL included.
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
  // An encoded surrogate means Node did not replace lone ones. The UTF-16 path handles it.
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

  /// Compiles one file. `call_js` is `callJs(id, argsJson) -> resultJson`, or undefined.
  /// `syntax_hint` picks the dialect of an unnamed file. `prefix` overrides `classNamePrefix`.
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
    let mut clock = stylex_compiler::stages::Clock::start();
    let (code, source_lone, source_mapped) = utf8_of(code)?;
    clock.lap(stylex_compiler::stages::NAPI_IN);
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

/// Records the evaluator built-ins this Node lacks. js/main.js calls it at load.
#[napi(js_name = "checkBuiltins")]
pub fn check_builtins(env: Env) -> Result<()> {
  use napi::sys;
  let raw = env.raw();
  // SAFETY (every napi call below): plain calls on this call's env and handle scope.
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
  for (owner, methods) in stylex_compiler::builtins::builtin_groups() {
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
  stylex_compiler::builtins::set_missing_builtins(missing);
  Ok(())
}

/// Distinguish a receiver read from the word "this" in text, comments or property names.
/// Function.prototype.toString returns either an expression or a method definition.
#[napi(js_name = "usesThis")]
pub fn uses_this(source: String) -> bool {
  use oxc_ast_visit::Visit;
  struct Receiver(bool);
  impl<'a> Visit<'a> for Receiver {
    fn visit_this_expression(&mut self, _: &oxc_ast::ast::ThisExpression) {
      self.0 = true;
    }
  }
  let parse = |text: &str| {
    let alloc = oxc_allocator::Allocator::default();
    let expr = oxc_parser::Parser::new(&alloc, text, oxc_span::SourceType::default())
      .parse_expression()
      .ok()?;
    let mut visitor = Receiver(false);
    visitor.visit_expression(&expr);
    Some(visitor.0)
  };
  parse(&source)
    .or_else(|| parse(&format!("{{{source}}}")))
    .unwrap_or(true)
}

/// Runs a function from the compiled file that a JS callback calls (`eval::call_closure`).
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
    Outcome::Json(text) => Ok(text),
    Outcome::Output(_) => Err(Error::new(
      Status::GenericFailure,
      "unexpected transform output",
    )),
  }
}

/// Per-stage timing for the benchmark. Returns the totals so far in microseconds.
#[napi(js_name = "stageTimes")]
pub fn stage_times(on: bool) -> Value {
  Value::Object(
    stylex_compiler::stages::set(on)
      .into_iter()
      .map(|(k, v)| (k.to_string(), serde_json::json!(v)))
      .collect(),
  )
}

/// V8 code cache bytes for `key`, as V8-owned copies (external buffers cost a GC at startup).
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
