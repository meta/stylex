//! A JS-like value model for evaluated StyleX arguments, with the JS coercions it needs.

use std::rc::Rc;

use crate::fx::IndexMap;
use serde_json::Value as J;
use stylex_css::utils::number::{is_js_whitespace, to_js_string};

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
  /// Absent array slot. Indexed reads see undefined, enumeration skips it.
  Hole,
  Undefined,
  Null,
  Bool(bool),
  Num(f64),
  Str(String),
  Arr(Array),
  Obj(Rc<Obj>),
  /// A `defineVars` export of another `.stylex` file (file, export). `Rc` keeps `Val` small.
  VarsProxy(Rc<(String, String)>),
  /// A JS function from the options (an `env` function), by JS-side id.
  JsFn(u32),
  /// An arrow function closure made by one evaluator: (evaluator id, closure index).
  Closure(u32, u32),
  /// A non-plain host value by JS-side id, read live as Babel does. `true` for a symbol.
  JsObj(u32, bool),
}

pub type Obj = IndexMap<String, Val>;

/// A match is an array of captures with additional enumerable properties.
#[derive(Clone, Debug, PartialEq)]
pub struct Array {
  pub items: Rc<Vec<Val>>,
  pub props: Option<Rc<Obj>>,
}

impl From<Vec<Val>> for Array {
  fn from(items: Vec<Val>) -> Self {
    Self {
      items: items.into(),
      props: None,
    }
  }
}

impl std::ops::Deref for Array {
  type Target = [Val];
  fn deref(&self) -> &[Val] {
    &self.items
  }
}

impl Array {
  fn slot(&self, index: usize) -> Option<&Val> {
    self.get(index).filter(|v| !matches!(v, Val::Hole))
  }

  pub fn read(&self, index: usize) -> &Val {
    self.slot(index).unwrap_or(&Val::Undefined)
  }

  /// Array iteration reads every index, including absent ones.
  pub fn elements(&self) -> impl DoubleEndedIterator<Item = &Val> {
    (0..self.len()).map(|i| self.read(i))
  }

  /// Only indices present on the array, in ascending order.
  pub fn indexed(&self) -> impl DoubleEndedIterator<Item = (usize, &Val)> {
    self
      .iter()
      .enumerate()
      .filter(|(_, v)| !matches!(v, Val::Hole))
  }

  pub fn has_own(&self, key: &str) -> bool {
    key == "length"
      || self.named(key).is_some()
      || (is_index_key(key) && self.slot(key.parse().unwrap()).is_some())
  }

  pub fn named(&self, key: &str) -> Option<&Val> {
    self.props.as_ref()?.get(key)
  }

  pub fn values(&self) -> impl Iterator<Item = &Val> {
    self
      .iter()
      .chain(self.props.iter().flat_map(|p| p.values()))
  }

  pub fn entries(&self) -> impl Iterator<Item = (String, Val)> {
    let indexed = self.indexed().map(|(i, v)| (i.to_string(), v.clone()));
    let named = self
      .props
      .iter()
      .flat_map(|p| p.iter())
      .map(|(k, v)| (k.clone(), v.clone()));
    indexed.chain(named)
  }
}

impl Val {
  /// Joining JS strings can put the two halves of a surrogate pair back together.
  /// Restore the code point before comparing, iterating, or emitting the string.
  pub(crate) fn joined(s: String) -> Self {
    use stylex_css::utils::lone;
    if lone::is_on() && lone::has_mapped_range(&s) {
      Self::Str(lone::from_units(&lone::units(&s).collect::<Vec<_>>()))
    } else {
      Self::Str(s)
    }
  }

  pub fn truthy(&self) -> bool {
    match self {
      Val::Hole | Val::Undefined | Val::Null => false,
      Val::Bool(b) => *b,
      Val::Num(n) => *n != 0.0 && !n.is_nan(),
      Val::Str(s) => !s.is_empty(),
      _ => true,
    }
  }

  /// `String(value)` for primitives.
  pub fn to_js_string(&self) -> Option<String> {
    Some(match self {
      Val::Hole | Val::Undefined => "undefined".into(),
      Val::Null => "null".into(),
      Val::Bool(b) => b.to_string(),
      Val::Num(n) => to_js_string(*n),
      Val::Str(s) => s.clone(),
      _ => return None,
    })
  }

  pub fn as_obj(&self) -> Option<&Obj> {
    match self {
      Val::Obj(o) => Some(o),
      _ => None,
    }
  }

  pub fn type_of(&self) -> &'static str {
    match self {
      Val::Hole | Val::Undefined => "undefined",
      Val::Null | Val::Arr(_) | Val::Obj(_) | Val::VarsProxy(..) => "object",
      Val::Bool(_) => "boolean",
      Val::Num(_) => "number",
      Val::Str(_) => "string",
      Val::JsFn(_) | Val::Closure(..) => "function",
      Val::JsObj(_, true) => "symbol",
      Val::JsObj(_, false) => "object",
    }
  }

  pub fn is_fn(&self) -> bool {
    matches!(self, Val::JsFn(_) | Val::Closure(..))
  }

  pub fn is_primitive(&self) -> bool {
    !matches!(
      self,
      Val::Arr(_)
        | Val::Obj(_)
        | Val::VarsProxy(..)
        | Val::JsFn(_)
        | Val::Closure(..)
        | Val::JsObj(_, false)
    )
  }

  /// Encodes a value as bridge JSON, the format `encodeValue` in js/options.js describes.
  pub fn to_bridge_json(&self) -> J {
    let tag = |s: &str| serde_json::json!({ "__oxs": s });
    match self {
      Val::Hole => tag("hole"),
      Val::Undefined => tag("undefined"),
      Val::Null => J::Null,
      Val::Bool(b) => J::Bool(*b),
      Val::Num(n) if n.is_nan() => tag("NaN"),
      Val::Num(n) if n.is_infinite() => tag(if *n > 0.0 { "Infinity" } else { "-Infinity" }),
      Val::Num(n) if *n == 0.0 && n.is_sign_negative() => tag("-0"),
      Val::Num(n) => {
        if n.fract() == 0.0 && n.abs() < 9.0e15 {
          J::from(*n as i64)
        } else {
          serde_json::json!(n)
        }
      },
      Val::Str(s) => J::String(s.clone()),
      Val::Arr(a) => {
        let items = J::Array(a.iter().map(Val::to_bridge_json).collect());
        match &a.props {
          Some(props) => {
            serde_json::json!({ "__oxsArray": items, "props": Val::Obj(props.clone()).to_bridge_json() })
          },
          None => items,
        }
      },
      Val::Obj(o) => J::Object(
        o.iter()
          .map(|(k, v)| (k.clone(), v.to_bridge_json()))
          .collect(),
      ),
      Val::VarsProxy(..) => tag("undefined"),
      Val::JsFn(id) => serde_json::json!({ "__oxsFn": id }),
      Val::JsObj(id, _) => serde_json::json!({ "__oxsRef": id }),
      // A compiled-file closure. js/index.js makes it a function that runs it during the transform.
      Val::Closure(owner, idx) => serde_json::json!({ "__oxsClosure": [owner, idx] }),
    }
  }
}

/// Converts bridge JSON (see `encodeValue` in js/options.js) to a value.
pub fn from_bridge_json(j: &J) -> Val {
  match j {
    J::Null => Val::Null,
    J::Bool(x) => Val::Bool(*x),
    J::Number(n) => Val::Num(n.as_f64().unwrap_or(0.0)),
    J::String(s) => Val::Str(s.clone()),
    J::Array(a) => Val::Arr(a.iter().map(from_bridge_json).collect::<Vec<_>>().into()),
    J::Object(o) => {
      if o.len() == 2
        && let (Some(J::Array(items)), Some(props)) = (o.get("__oxsArray"), o.get("props"))
        && let Val::Obj(props) = from_bridge_json(props)
      {
        return Val::Arr(Array {
          items: Rc::new(items.iter().map(from_bridge_json).collect()),
          props: Some(props),
        });
      }
      if o.len() == 1 {
        if let Some(J::String(t)) = o.get("__oxs") {
          return match t.as_str() {
            "hole" => Val::Hole,
            "undefined" => Val::Undefined,
            "NaN" => Val::Num(f64::NAN),
            "Infinity" => Val::Num(f64::INFINITY),
            "-Infinity" => Val::Num(f64::NEG_INFINITY),
            "-0" => Val::Num(-0.0),
            _ => Val::Undefined,
          };
        }
        if let Some(id) = js_fn_id(j) {
          return Val::JsFn(id);
        }
      }
      if o.len() == 2
        && let (Some(id), Some(J::String(t))) = (o.get("__oxsRef").and_then(J::as_u64), o.get("t"))
      {
        return Val::JsObj(id as u32, t == "symbol");
      }
      Val::Obj(
        js_order(
          o.iter()
            .map(|(k, v)| (k.clone(), from_bridge_json(v)))
            .collect(),
        )
        .into(),
      )
    },
  }
}

/// The function id in a `{"__oxsFn": id}` marker.
pub fn js_fn_id(j: &J) -> Option<u32> {
  let o = j.as_object()?;
  if o.len() != 1 {
    return None;
  }
  o.get("__oxsFn")?.as_u64().map(|n| n as u32)
}

/// `String(f)` of an evaluated arrow in Babel, the source of the plugin's `evaluatedFn` closure.
pub const CLOSURE_SOURCE: &str = "(...args) => {\n        const identifierEntries = identParams.map((ident, index) => [ident, args[index]]);\n        const identifiersObj = Object.fromEntries(identifierEntries);\n        const result = evaluate(evaluatedExpr, state.traversalState, {\n          ...state.functions,\n          identifiers: {\n            ...state.functions.identifiers,\n            ...identifiersObj\n          }\n        });\n        if (!result.confident) {\n          throw new Error(result.reason ?? NON_CONSTANT);\n        }\n        return result.value;\n      }";

/// How V8 names a value in a TypeError message (`'#<Object>'`, `'[object Array]'`).
pub fn v8_name(v: &Val, proxy_str: &dyn Fn(&str, &str) -> String) -> String {
  match v {
    Val::Obj(_) => "#<Object>".into(),
    Val::Arr(_) => "[object Array]".into(),
    v => js_str(v, proxy_str),
  }
}

/// `String(value)` for every value. `proxy_str` renders a vars proxy (its `toString`).
pub fn js_str(v: &Val, proxy_str: &dyn Fn(&str, &str) -> String) -> String {
  match v {
    Val::Arr(a) => {
      let mut out = String::new();
      for (i, e) in a.iter().enumerate() {
        if i > 0 {
          out.push(',');
        }
        if !matches!(e, Val::Hole | Val::Undefined | Val::Null) {
          out.push_str(&js_str(e, proxy_str));
        }
      }
      out
    },
    Val::Obj(_) => "[object Object]".into(),
    Val::VarsProxy(p) => proxy_str(&p.0, &p.1),
    Val::Closure(..) => CLOSURE_SOURCE.into(),
    Val::JsFn(_) => "function () { [native code] }".into(),
    Val::JsObj(id, _) => crate::eval::host_string(*id),
    v => v.to_js_string().unwrap_or_default(),
  }
}

/// `ToPrimitive(value)`: objects become their string form.
pub fn to_primitive(v: &Val, proxy_str: &dyn Fn(&str, &str) -> String) -> Val {
  if v.is_primitive() {
    v.clone()
  } else {
    Val::Str(js_str(v, proxy_str))
  }
}

pub fn to_number(v: &Val) -> f64 {
  match v {
    Val::Undefined => f64::NAN,
    Val::Null => 0.0,
    Val::Bool(b) => f64::from(u8::from(*b)),
    Val::Num(n) => *n,
    Val::Str(s) => str_to_number(s),
    Val::Arr(_) => str_to_number(&js_str(v, &|_, _| String::new())),
    _ => f64::NAN,
  }
}

/// ASCII `digits` in `radix` as V8 rounds them. Exact in radix 10 and powers of two, else doubles.
pub fn digits_to_f64(digits: &str, radix: u32) -> f64 {
  if radix == 10 {
    return digits.parse().unwrap_or(f64::NAN);
  }
  if radix.is_power_of_two() {
    use num_bigint::BigUint;
    use num_traits::ToPrimitive;
    return BigUint::parse_bytes(digits.as_bytes(), radix)
      .and_then(|n| n.to_f64())
      .unwrap_or(f64::NAN);
  }
  let mut n = 0f64;
  for c in digits.chars() {
    n = n * f64::from(radix) + f64::from(c.to_digit(radix).unwrap_or(0));
  }
  n
}

/// ECMA-262 `StringToNumber`.
pub fn str_to_number(s: &str) -> f64 {
  let t = s.trim_matches(is_js_whitespace);
  if t.is_empty() {
    return 0.0;
  }
  let b = t.as_bytes();
  if b.len() > 2 && b[0] == b'0' {
    let radix = match b[1] {
      b'x' | b'X' => 16,
      b'o' | b'O' => 8,
      b'b' | b'B' => 2,
      _ => 0,
    };
    if radix != 0 {
      let digits = &t[2..];
      if !digits.chars().all(|c| c.is_digit(radix)) {
        return f64::NAN;
      }
      return digits_to_f64(digits, radix);
    }
  }
  let (sign, body) = match b[0] {
    b'-' => (-1.0, &t[1..]),
    b'+' => (1.0, &t[1..]),
    _ => (1.0, t),
  };
  if body == "Infinity" {
    return sign * f64::INFINITY;
  }
  // StrUnsignedDecimalLiteral: digits [. digits] [e[+-]digits] or . digits [exponent].
  let bb = body.as_bytes();
  let mut i = 0;
  let mut digits = 0;
  while i < bb.len() && bb[i].is_ascii_digit() {
    i += 1;
    digits += 1;
  }
  if i < bb.len() && bb[i] == b'.' {
    i += 1;
    while i < bb.len() && bb[i].is_ascii_digit() {
      i += 1;
      digits += 1;
    }
  }
  if digits == 0 {
    return f64::NAN;
  }
  if i < bb.len() && (bb[i] == b'e' || bb[i] == b'E') {
    i += 1;
    if i < bb.len() && (bb[i] == b'+' || bb[i] == b'-') {
      i += 1;
    }
    let start = i;
    while i < bb.len() && bb[i].is_ascii_digit() {
      i += 1;
    }
    if i == start {
      return f64::NAN;
    }
  }
  if i != bb.len() {
    return f64::NAN;
  }
  sign * body.parse::<f64>().unwrap_or(f64::NAN)
}

pub fn to_int32(n: f64) -> i32 {
  to_uint32(n) as i32
}

pub fn to_uint32(n: f64) -> u32 {
  if !n.is_finite() {
    return 0;
  }
  let m = n.trunc().rem_euclid(4294967296.0);
  m as u32
}

/// `a === b`. Clones of an evaluated object share its allocation.
pub fn strict_eq(a: &Val, b: &Val) -> bool {
  match (a, b) {
    (Val::Undefined, Val::Undefined) | (Val::Null, Val::Null) => true,
    (Val::Bool(x), Val::Bool(y)) => x == y,
    (Val::Num(x), Val::Num(y)) => x == y,
    (Val::Str(x), Val::Str(y)) => x == y,
    (Val::Arr(x), Val::Arr(y)) => Rc::ptr_eq(&x.items, &y.items),
    (Val::Obj(x), Val::Obj(y)) => Rc::ptr_eq(x, y),
    (Val::JsFn(x), Val::JsFn(y)) => x == y,
    (Val::JsObj(x, _), Val::JsObj(y, _)) => x == y,
    (Val::Closure(a, b), Val::Closure(c, d)) => a == c && b == d,
    _ => false,
  }
}

/// `Object.is(a, b)`.
pub fn same_value(a: &Val, b: &Val) -> bool {
  match (a, b) {
    (Val::Num(x), Val::Num(y)) => {
      (x.is_nan() && y.is_nan()) || (x == y && x.is_sign_negative() == y.is_sign_negative())
    },
    _ => strict_eq(a, b),
  }
}

/// `a == b`.
pub fn loose_eq(a: &Val, b: &Val, proxy_str: &dyn Fn(&str, &str) -> String) -> bool {
  use Val::*;
  match (a, b) {
    (Undefined | Null, Undefined | Null) => true,
    (Undefined | Null, _) | (_, Undefined | Null) => false,
    (Num(_), Str(_)) | (Str(_), Num(_)) => to_number(a) == to_number(b),
    (Bool(_), _) => loose_eq(&Num(to_number(a)), b, proxy_str),
    (_, Bool(_)) => loose_eq(a, &Num(to_number(b)), proxy_str),
    _ if a.is_primitive() && !b.is_primitive() => {
      loose_eq(a, &to_primitive(b, proxy_str), proxy_str)
    },
    _ if !a.is_primitive() && b.is_primitive() => {
      loose_eq(&to_primitive(a, proxy_str), b, proxy_str)
    },
    _ => strict_eq(a, b),
  }
}

/// `a < b` (`IsLessThan`). `None` is undefined (a NaN comparison).
pub fn less_than(a: &Val, b: &Val, proxy_str: &dyn Fn(&str, &str) -> String) -> Option<bool> {
  let pa = to_primitive(a, proxy_str);
  let pb = to_primitive(b, proxy_str);
  if let (Val::Str(x), Val::Str(y)) = (&pa, &pb) {
    return Some(stylex_css::utils::lone::units(x).lt(stylex_css::utils::lone::units(y)));
  }
  let (x, y) = (to_number(&pa), to_number(&pb));
  if x.is_nan() || y.is_nan() {
    None
  } else {
    Some(x < y)
  }
}

/// `Math.pow` / `**` as the host Node computes them, else `f64::powf` after the JS-only cases.
pub fn js_pow(x: f64, y: f64) -> f64 {
  if y.is_nan() || (x.abs() == 1.0 && y.is_infinite()) {
    return f64::NAN;
  }
  crate::builtins::host_math("pow", &[x, y]).unwrap_or_else(|| x.powf(y))
}

/// Prints a value as a JS expression (Babel reprints it, so layout does not matter).
pub fn to_js(v: &Val, out: &mut String) {
  match v {
    Val::Hole => {},
    Val::Undefined => out.push_str("undefined"),
    Val::Null => out.push_str("null"),
    Val::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
    Val::Num(n) => {
      if *n < 0.0 {
        out.push('-');
        out.push_str(&to_js_string(-*n));
      } else {
        out.push_str(&to_js_string(*n))
      }
    },
    Val::Str(s) => out.push_str(&js_string(s)),
    Val::Arr(a) => {
      out.push('[');
      for (i, e) in a.iter().enumerate() {
        if i > 0 {
          out.push_str(", ");
        }
        to_js(e, out);
      }
      if matches!(a.last(), Some(Val::Hole)) {
        out.push(',');
      }
      out.push(']');
    },
    Val::Obj(o) => {
      out.push('{');
      for (i, (k, e)) in o.iter().enumerate() {
        if i > 0 {
          out.push(',');
        }
        out.push('\n');
        out.push_str(&js_key(k));
        out.push_str(": ");
        to_js(e, out);
      }
      out.push_str("\n}");
    },
    Val::VarsProxy(..) | Val::JsFn(_) | Val::Closure(..) | Val::JsObj(..) => {
      out.push_str("undefined")
    },
  }
}

/// True for a key a JS object enumerates first, as an array index.
pub fn is_index_key(k: &str) -> bool {
  k == "0"
    || (!k.is_empty()
      && !k.starts_with('0')
      && k.len() < 10
      && k.bytes().all(|b| b.is_ascii_digit()))
}

/// Reorders keys the way a JS object enumerates them: array-index keys first, ascending.
pub fn js_order<V>(o: IndexMap<String, V>) -> IndexMap<String, V> {
  if !o.keys().any(|k| is_index_key(k)) {
    return o;
  }
  let mut idx: Vec<(u64, String, V)> = vec![];
  let mut rest = IndexMap::default();
  for (k, v) in o {
    if is_index_key(&k) {
      idx.push((k.parse().unwrap(), k, v));
    } else {
      rest.insert(k, v);
    }
  }
  idx.sort_by_key(|(n, _, _)| *n);
  let mut out: IndexMap<String, V> = idx.into_iter().map(|(_, k, v)| (k, v)).collect();
  out.extend(rest);
  out
}

/// A double-quoted JS string literal escaped like Babel's generator (jsesc, `minimal: false`).
pub fn js_string(s: &str) -> String {
  use std::fmt::Write;
  let mut out = String::with_capacity(s.len() + 2);
  out.push('"');
  let mut chars = s.chars().peekable();
  while let Some(c) = chars.next() {
    match c {
      '"' => out.push_str("\\\""),
      '\\' => out.push_str("\\\\"),
      '\n' => out.push_str("\\n"),
      '\r' => out.push_str("\\r"),
      '\t' => out.push_str("\\t"),
      '\u{8}' => out.push_str("\\b"),
      '\u{c}' => out.push_str("\\f"),
      '\0' if !chars.peek().is_some_and(|n| n.is_ascii_digit()) => out.push_str("\\0"),
      ' '..='~' => out.push(c),
      c if (c as u32) < 0x100 => {
        let _ = write!(out, "\\x{:02X}", c as u32);
      },
      c if let Some(u) = stylex_css::utils::lone::unit(c) => {
        let _ = write!(out, "\\u{:04X}", u);
      },
      c => {
        let mut buf = [0u16; 2];
        for u in c.encode_utf16(&mut buf) {
          let _ = write!(out, "\\u{:04X}", u);
        }
      },
    }
  }
  out.push('"');
  out
}

pub fn is_valid_ident(k: &str) -> bool {
  let mut chars = k.chars();
  match chars.next() {
    Some(c) if c == '$' || c == '_' || c.is_alphabetic() => {},
    _ => return false,
  }
  chars.all(|c| c == '$' || c == '_' || c.is_alphanumeric())
}

pub fn js_key(k: &str) -> String {
  if is_valid_ident(k) {
    k.to_string()
  } else {
    js_string(k)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn string_to_number_matches_js() {
    assert_eq!(str_to_number(" 12 "), 12.0);
    assert_eq!(str_to_number(""), 0.0);
    assert_eq!(str_to_number("0x10"), 16.0);
    assert!(str_to_number("-0x10").is_nan());
    assert!(str_to_number("12px").is_nan());
    assert!(str_to_number("inf").is_nan());
    assert_eq!(str_to_number("-Infinity"), f64::NEG_INFINITY);
    assert_eq!(str_to_number(".5e1"), 5.0);
    assert!(str_to_number("1e").is_nan());
    assert!(str_to_number(".").is_nan());
  }
}
