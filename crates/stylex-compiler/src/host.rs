//! Host-independent execution, diagnostics and rule serialization.
use crate::options::Opts;
use crate::value::Val;
use serde_json::{Value, json};

/// Outcome of a JS module resolver.
#[derive(Debug, Clone, PartialEq)]
pub enum Resolved {
  /// An absolute file path.
  File(String),
  /// The resolver ran and found nothing (Babel then treats the import as unresolved).
  NotFound,
}

/// Resolves `import_path` from `source_file` through the JS resolver (custom or Jest's).
/// `None` means there is no JS resolver, so resolve natively.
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

thread_local! {
  /// Panics on this thread are caught and reported as errors while this is above zero.
  static QUIET: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Runs `f` with panics on this thread kept off stderr. The hook is installed once per process.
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

pub fn panic_message(p: Box<dyn std::any::Any + Send>) -> String {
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

/// A transform needs at least this much stack left, or it moves to a fresh stack.
#[cfg(not(target_arch = "wasm32"))]
const RUN_RED_ZONE: usize = 256 << 20;
pub const COMPILER_STACK_SIZE: usize = 512 * 1024 * 1024;

/// A finished transform, before it crosses into JS.
pub struct Done {
  pub out: crate::transform::Output,
  pub warnings: Vec<String>,
}

/// The error of a transform that needs a host callback it was not given.
pub const NEEDS_HOST: &str = "\u{0}needs-host";

/// Runs one transform with panics captured. `Err` is the message, with a `\u{0}`-separated
/// position appended (`line:column:endLine:endColumn`, or `parse:line:column:index`).
pub fn run(code: &str, opts: &Opts) -> std::result::Result<Done, String> {
  // A transform nested in a callback keeps the outer transform's warnings apart.
  let outer = crate::diagnostics::take_warnings();
  let outer_wanted = crate::builtins::take_host_wanted();
  // Rust callers on a small stack get a big one. The parse and passes recurse per nesting level.
  let r = quietly(|| {
    let compile = || {
      std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::transform::transform(code, opts)
      }))
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
      stacker::maybe_grow(RUN_RED_ZONE, COMPILER_STACK_SIZE, compile)
    }
    #[cfg(target_arch = "wasm32")]
    {
      compile()
    }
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

/// A `defineConsts` value as Babel's metadata keeps it. NaN and the infinities are tagged
/// (`{"__oxs":"NaN"}`) and other non-JSON values print as strings.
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

/// The rules as one string js/main.js splits instead of parsing JSON (3x faster there).
/// None when a rule cannot be packed. Those use the JSON form.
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
    // Shortest round-trip text, so `+text` in JS matches JSON.parse.
    let p = inj.priority;
    if p.fract() == 0.0 && p.abs() < 1e15 && !(p == 0.0 && p.is_sign_negative()) {
      let _ = write!(t, "{}", p as i64);
    } else {
      let _ = write!(t, "{p}");
    }
  }
  Some(t)
}

/// `rules_json` written straight to text, and whether it holds a tagged non-finite number.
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
