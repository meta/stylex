//! JS built-ins Babel's evaluator can call. Results and TypeErrors follow Node, where Babel runs.

use stylex_css::utils::number::{is_js_whitespace, parse_js_float, to_js_string};

use crate::diagnostics::{Res, StxErr};
use crate::value::{
  Array, Obj, Val, js_order, js_pow, js_str, same_value, strict_eq, to_int32, to_number, to_uint32,
};

pub type ProxyStr<'x> = &'x dyn Fn(&str, &str) -> String;
/// Calls a closure or host function value.
pub type CallFn<'x> = &'x mut dyn FnMut(&Val, Vec<Val>) -> Res<Val>;

/// An error Node throws during Babel's evaluation. A plain error with no code frame.
pub fn thrown(msg: String) -> StxErr {
  StxErr::new(msg, Some(crate::diagnostics::NO_FRAME))
}

pub fn type_error<T>(msg: String) -> Res<T> {
  Err(thrown(msg))
}

/// V8's longest string (`String::kMaxLength`). Longer results throw `Invalid string length`.
const MAX_STRING_LENGTH: f64 = 536870888.0;

fn check_len(n: f64) -> Res<()> {
  if n > MAX_STRING_LENGTH {
    return Err(StxErr::new(
      "Invalid string length",
      Some(crate::diagnostics::NO_FRAME),
    ));
  }
  Ok(())
}

/// Throws V8's `Invalid string length` when `parts` joined would pass V8's limit, as Babel does.
pub(crate) fn check_joined_len<'s>(parts: impl Iterator<Item = &'s str> + Clone) -> Res<()> {
  let bytes: usize = parts.clone().map(str::len).sum();
  if bytes as f64 <= MAX_STRING_LENGTH {
    return Ok(());
  }
  check_len(
    parts
      .map(|p| stylex_css::utils::lone::units(p).count())
      .sum::<usize>() as f64,
  )
}

pub const VALID_CALLEES: [&str; 5] = ["String", "Number", "Math", "Object", "Array"];

/// Built-ins the host Node lacks. Babel deopts on calls to them. Set by `host::check_builtins`.
static MISSING: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());
static ANY_MISSING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_missing_builtins(names: Vec<String>) {
  ANY_MISSING.store(!names.is_empty(), std::sync::atomic::Ordering::Relaxed);
  *MISSING.write().unwrap() = names;
}

fn host_has(owner: &str, name: &str) -> bool {
  !ANY_MISSING.load(std::sync::atomic::Ordering::Relaxed)
    || !is_listed(&MISSING.read().unwrap(), owner, name)
}

fn is_listed(missing: &[String], owner: &str, name: &str) -> bool {
  missing.iter().any(|m| {
    m.len() == owner.len() + 1 + name.len()
      && m.starts_with(owner)
      && m.as_bytes()[owner.len()] == b'.'
      && m.ends_with(name)
  })
}

/// Every built-in the evaluator may call, by owner, for `host::check_builtins`.
pub fn builtin_groups() -> impl Iterator<Item = (&'static str, &'static [&'static str])> {
  VALID_CALLEES
    .iter()
    .map(|&c| (c, callee_methods(c)))
    .chain([
      ("String.prototype", STRING_METHODS),
      ("Array.prototype", ARRAY_METHODS),
      ("Number.prototype", NUMBER_METHODS),
      ("Object.prototype", OBJECT_METHODS),
    ])
}

fn callee_methods(callee: &str) -> &'static [&'static str] {
  match callee {
    "String" => &["fromCharCode", "fromCodePoint", "raw"],
    "Number" => &[
      "isFinite",
      "isInteger",
      "isNaN",
      "isSafeInteger",
      "parseFloat",
      "parseInt",
    ],
    "Math" => &[
      "abs", "acos", "acosh", "asin", "asinh", "atan", "atan2", "atanh", "cbrt", "ceil", "clz32",
      "cos", "cosh", "exp", "expm1", "f16round", "floor", "fround", "hypot", "imul", "log",
      "log10", "log1p", "log2", "max", "min", "pow", "round", "sign", "sin", "sinh", "sqrt", "tan",
      "tanh", "trunc",
    ],
    "Object" => &[
      "entries",
      "fromEntries",
      "getOwnPropertyNames",
      "getOwnPropertySymbols",
      "groupBy",
      "hasOwn",
      "is",
      "isExtensible",
      "isFrozen",
      "isSealed",
      "keys",
      "values",
    ],
    "Array" => &["from", "isArray", "of"],
    _ => &[],
  }
}

/// `Math` functions whose last digit depends on the Node build. They fold in the host if any.
pub const HOST_MATH_FNS: [&str; 21] = [
  "acos", "acosh", "asin", "asinh", "atan", "atan2", "atanh", "cbrt", "cos", "cosh", "exp",
  "expm1", "log", "log10", "log1p", "log2", "pow", "sin", "sinh", "tan", "tanh",
];

thread_local! {
  /// A string method needed the host Node and this transform had no callback for it.
  static HOST_WANTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Takes whether the transform needed the host. js/main.js then recompiles with a host callback.
pub fn take_host_wanted() -> bool {
  HOST_WANTED.with(|w| w.replace(false))
}

pub fn set_host_wanted() {
  HOST_WANTED.with(|w| w.set(true));
}

/// Use Node's ICU data and regular expression engine. Without a host, record the need.
fn host_string_method(name: &str, this: &str, args: &[Val]) -> Option<Res<Val>> {
  let mut req = vec![
    Val::Str("strmethod".into()),
    Val::Str(name.into()),
    Val::Str(this.into()),
  ];
  req.extend(args.iter().cloned());
  match crate::eval::call_js(crate::eval::HOST_OP, &req) {
    None => {
      set_host_wanted();
      None
    },
    Some(Ok(v)) => Some(Ok(v)),
    Some(Err(msg)) => Some(Err(thrown(msg))),
  }
}

/// `Math[name](...args)` in the host Node (js/main.js), `None` without one.
pub fn host_math(name: &str, args: &[f64]) -> Option<f64> {
  let mut req = vec![Val::Str("math".into()), Val::Str(name.into())];
  req.extend(args.iter().map(|&n| Val::Num(n)));
  match crate::eval::call_js(crate::eval::HOST_OP, &req)? {
    Ok(Val::Num(n)) => Some(n),
    _ => None,
  }
}

pub fn is_valid_callee_method(callee: &str, method: &str) -> bool {
  callee_methods(callee).contains(&method) && host_has(callee, method)
}

fn arg(args: &[Val], i: usize) -> Val {
  args.get(i).cloned().unwrap_or(Val::Undefined)
}

fn num(args: &[Val], i: usize) -> f64 {
  args.get(i).map(to_number).unwrap_or(f64::NAN)
}

fn to_integer(n: f64) -> f64 {
  if n.is_nan() { 0.0 } else { n.trunc() }
}

fn utf16(s: &str) -> Vec<u16> {
  stylex_css::utils::lone::units(s).collect()
}

/// Lone surrogates survive (`stylex_css::utils::lone`).
fn from16(u: &[u16]) -> String {
  stylex_css::utils::lone::from_units(u)
}

/// A relative index argument (`slice`, `at`) clamped to `0..=len`.
fn rel_index(v: &Val, len: usize, default: f64) -> usize {
  let n = if matches!(v, Val::Undefined) {
    default
  } else {
    to_integer(to_number(v))
  };
  let len_f = len as f64;
  let r = if n < 0.0 {
    (len_f + n).max(0.0)
  } else {
    n.min(len_f)
  };
  r as usize
}

/// `Object.keys` order for a value that converts to an object.
fn own_entries(v: &Val, what: &str) -> Res<Vec<(String, Val)>> {
  Ok(match v {
    Val::Undefined | Val::Null => {
      return type_error(format!("Cannot convert undefined or null to object{what}"));
    },
    Val::Obj(o) => o.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
    Val::Arr(a) => a.entries().collect(),
    Val::Str(s) => utf16(s)
      .iter()
      .enumerate()
      .map(|(i, u)| (i.to_string(), Val::Str(from16(&[*u]))))
      .collect(),
    _ => vec![],
  })
}

/// The non-enumerable length of strings and arrays is still an own property.
fn has_own(v: &Val, key: &str) -> Res<bool> {
  match v {
    Val::Arr(a) => Ok(a.has_own(key)),
    Val::Str(_) if key == "length" => Ok(true),
    _ => Ok(own_entries(v, "")?.iter().any(|(k, _)| k == key)),
  }
}

fn js_round(x: f64) -> f64 {
  if !x.is_finite() || x.fract() == 0.0 {
    return x;
  }
  let f = x.floor();
  let r = if x - f >= 0.5 { f + 1.0 } else { f };
  if r == 0.0 && x < 0.0 { -0.0 } else { r }
}

fn f16_round(x: f64) -> f64 {
  if !x.is_finite() || x == 0.0 {
    return x;
  }
  let a = x.abs();
  if a >= 65520.0 {
    return f64::INFINITY.copysign(x);
  }
  // Round to an 11-bit significand (10 explicit bits), ties to even, with subnormals below 2^-14.
  // Exponent from the bits. A host `log2` can round up just below a power of two.
  let e = (((a.to_bits() >> 52) & 0x7ff) as i32 - 1023).max(-14);
  let quantum = 2f64.powi(e - 10);
  let q = a / quantum;
  let fl = q.floor();
  let diff = q - fl;
  let r = if diff > 0.5 || (diff == 0.5 && fl % 2.0 != 0.0) {
    fl + 1.0
  } else {
    fl
  };
  (r * quantum).copysign(x)
}

/// A static method of a `VALID_CALLEES` global, or the global itself (`name == None`).
pub fn call_static(
  obj: &str,
  method: Option<&str>,
  args: &[Val],
  call: CallFn,
  ps: ProxyStr,
) -> Res<Val> {
  let Some(method) = method else {
    return Ok(match obj {
      "String" => Val::Str(args.first().map(|v| js_str(v, ps)).unwrap_or_default()),
      "Number" => Val::Num(args.first().map(to_number).unwrap_or(0.0)),
      "Array" => {
        if let [Val::Num(n)] = args {
          if *n < 0.0 || n.fract() != 0.0 || *n > 4294967295.0 {
            return type_error("Invalid array length".into());
          }
          // Node makes a sparse array. Refuse huge ones rather than allocate them.
          if *n > 16777216.0 {
            return type_error("Invalid array length".into());
          }
          Val::Arr(vec![Val::Hole; *n as usize].into())
        } else {
          Val::Arr(args.to_vec().into())
        }
      },
      "Object" => match arg(args, 0) {
        Val::Undefined | Val::Null => Val::Obj(Obj::default().into()),
        v => v,
      },
      _ => return type_error("func.apply is not a function".into()),
    });
  };
  // `Object` statics on live host values run in JS (`Object.keys` reads no getter).
  if obj == "Object"
    && args
      .iter()
      .any(|a| matches!(a, Val::JsObj(..) | Val::JsFn(_)))
  {
    let mut req = vec![
      Val::Str("static".into()),
      Val::Str(obj.into()),
      Val::Str(method.into()),
    ];
    req.extend(args.iter().cloned());
    return crate::eval::host_op(&req);
  }
  if obj == "Math" && HOST_MATH_FNS.contains(&method) {
    let arity = if matches!(method, "atan2" | "pow") {
      2
    } else {
      1
    };
    let nums: Vec<f64> = (0..arity).map(|i| num(args, i)).collect();
    if let Some(n) = host_math(method, &nums) {
      return Ok(Val::Num(n));
    }
  }
  let n1 = || num(args, 0);
  let math1 = |f: fn(f64) -> f64| Ok(Val::Num(f(num(args, 0))));
  match (obj, method) {
    ("String", "fromCharCode") => {
      let units: Vec<u16> = args
        .iter()
        .map(|a| to_uint32(to_number(a)) as u16)
        .collect();
      Ok(Val::Str(from16(&units)))
    },
    ("String", "fromCodePoint") => {
      let mut s = String::new();
      for a in args {
        let n = to_number(a);
        match (n.fract() == 0.0 && (0.0..=1114111.0).contains(&n)).then_some(n as u32) {
          Some(cp) => match char::from_u32(cp) {
            Some(c) => s.push(c),
            None => s.push_str(&from16(&[cp as u16])),
          },
          None => return Err(thrown(format!("Invalid code point {}", js_str(a, ps)))),
        }
      }
      Ok(Val::joined(s))
    },
    ("Number", "isFinite") => Ok(Val::Bool(
      matches!(arg(args, 0), Val::Num(n) if n.is_finite()),
    )),
    ("Number", "isNaN") => Ok(Val::Bool(matches!(arg(args, 0), Val::Num(n) if n.is_nan()))),
    ("Number", "isInteger") => Ok(Val::Bool(
      matches!(arg(args, 0), Val::Num(n) if n.is_finite() && n.fract() == 0.0),
    )),
    ("Number", "isSafeInteger") => Ok(Val::Bool(
      matches!(arg(args, 0), Val::Num(n) if n.is_finite() && n.fract() == 0.0 && n.abs() <= 9007199254740991.0),
    )),
    ("Number", "parseFloat") => Ok(Val::Num(
      parse_js_float(&js_str(&arg(args, 0), ps)).unwrap_or(f64::NAN),
    )),
    ("Number", "parseInt") => Ok(Val::Num(parse_int(
      &js_str(&arg(args, 0), ps),
      &arg(args, 1),
    ))),
    ("Math", "abs") => math1(f64::abs),
    ("Math", "acos") => math1(f64::acos),
    ("Math", "acosh") => math1(f64::acosh),
    ("Math", "asin") => math1(f64::asin),
    ("Math", "asinh") => math1(f64::asinh),
    ("Math", "atan") => math1(f64::atan),
    ("Math", "atanh") => math1(f64::atanh),
    ("Math", "cbrt") => math1(f64::cbrt),
    ("Math", "ceil") => math1(f64::ceil),
    ("Math", "cos") => math1(f64::cos),
    ("Math", "cosh") => math1(f64::cosh),
    ("Math", "exp") => math1(f64::exp),
    ("Math", "expm1") => math1(f64::exp_m1),
    ("Math", "floor") => math1(f64::floor),
    ("Math", "log") => math1(f64::ln),
    ("Math", "log10") => math1(f64::log10),
    ("Math", "log1p") => math1(f64::ln_1p),
    ("Math", "log2") => math1(f64::log2),
    ("Math", "sin") => math1(f64::sin),
    ("Math", "sinh") => math1(f64::sinh),
    ("Math", "sqrt") => math1(f64::sqrt),
    ("Math", "tan") => math1(f64::tan),
    ("Math", "tanh") => math1(f64::tanh),
    ("Math", "trunc") => math1(f64::trunc),
    ("Math", "round") => math1(js_round),
    ("Math", "fround") => Ok(Val::Num(f64::from(n1() as f32))),
    ("Math", "f16round") => math1(f16_round),
    ("Math", "sign") => math1(|x| {
      if x.is_nan() || x == 0.0 {
        x
      } else {
        x.signum()
      }
    }),
    ("Math", "clz32") => Ok(Val::Num(f64::from(to_uint32(n1()).leading_zeros()))),
    ("Math", "imul") => Ok(Val::Num(f64::from(
      to_int32(n1()).wrapping_mul(to_int32(num(args, 1))),
    ))),
    ("Math", "atan2") => Ok(Val::Num(num(args, 0).atan2(num(args, 1)))),
    ("Math", "pow") => Ok(Val::Num(js_pow(num(args, 0), num(args, 1)))),
    ("Math", "hypot") => {
      let ns: Vec<f64> = args.iter().map(to_number).collect();
      if ns.iter().any(|n| n.is_infinite()) {
        return Ok(Val::Num(f64::INFINITY));
      }
      if ns.iter().any(|n| n.is_nan()) {
        return Ok(Val::Num(f64::NAN));
      }
      // V8's algorithm: scale by the largest magnitude, then a Kahan-compensated sum of squares.
      let max = ns.iter().fold(0.0f64, |m, n| m.max(n.abs()));
      if max == 0.0 {
        return Ok(Val::Num(0.0));
      }
      let (mut sum, mut compensation) = (0.0f64, 0.0f64);
      for n in &ns {
        let r = n.abs() / max;
        let summand = r * r - compensation;
        let preliminary = sum + summand;
        compensation = (preliminary - sum) - summand;
        sum = preliminary;
      }
      Ok(Val::Num(sum.sqrt() * max))
    },
    ("Math", "max" | "min") => {
      let max = method == "max";
      let mut r = if max {
        f64::NEG_INFINITY
      } else {
        f64::INFINITY
      };
      let mut nan = false;
      for a in args {
        let n = to_number(a);
        if n.is_nan() {
          nan = true;
        } else if (max && (n > r || (n == 0.0 && r == 0.0 && r.is_sign_negative())))
          || (!max && (n < r || (n == 0.0 && r == 0.0 && n.is_sign_negative())))
        {
          r = n;
        }
      }
      Ok(Val::Num(if nan { f64::NAN } else { r }))
    },
    ("Object", "keys" | "getOwnPropertyNames") => {
      let mut keys: Vec<Val> = own_entries(&arg(args, 0), "")?
        .into_iter()
        .map(|(k, _)| Val::Str(k))
        .collect();
      if method == "getOwnPropertyNames" {
        match arg(args, 0) {
          Val::Arr(a) => keys.insert(a.indexed().count(), Val::Str("length".into())),
          Val::Str(_) => keys.push(Val::Str("length".into())),
          _ => {},
        }
      }
      Ok(Val::Arr(keys.into()))
    },
    ("Object", "values") => Ok(Val::Arr(
      own_entries(&arg(args, 0), "")?
        .into_iter()
        .map(|(_, v)| v)
        .collect::<Vec<_>>()
        .into(),
    )),
    ("Object", "entries") => Ok(Val::Arr(
      own_entries(&arg(args, 0), "")?
        .into_iter()
        .map(|(k, v)| Val::Arr(vec![Val::Str(k), v].into()))
        .collect::<Vec<_>>()
        .into(),
    )),
    ("Object", "getOwnPropertySymbols") => {
      own_entries(&arg(args, 0), "")?;
      Ok(Val::Arr(vec![].into()))
    },
    ("Object", "fromEntries") => {
      let Val::Arr(items) = arg(args, 0) else {
        return type_error(format!("{} is not iterable", js_str(&arg(args, 0), ps)));
      };
      let mut o = Obj::default();
      for it in std::rc::Rc::unwrap_or_clone(items.items) {
        let (k, v) = match &it {
          Val::Arr(kv) => (kv.read(0).clone(), kv.read(1).clone()),
          Val::Obj(m) => (
            m.get("0").cloned().unwrap_or(Val::Undefined),
            m.get("1").cloned().unwrap_or(Val::Undefined),
          ),
          v => {
            return type_error(format!(
              "Iterator value {} is not an entry object",
              js_str(v, ps)
            ));
          },
        };
        o.insert(js_str(&k, ps), v);
      }
      Ok(Val::Obj(js_order(o).into()))
    },
    ("Object", "hasOwn") => {
      let key = js_str(&arg(args, 1), ps);
      Ok(Val::Bool(has_own(&arg(args, 0), &key)?))
    },
    ("Object", "is") => Ok(Val::Bool(same_value(&arg(args, 0), &arg(args, 1)))),
    ("Object", "isExtensible") => Ok(Val::Bool(!arg(args, 0).is_primitive())),
    ("Object", "isFrozen" | "isSealed") => Ok(Val::Bool(match arg(args, 0) {
      Val::Obj(o) => o.is_empty() && false,
      Val::Arr(_) | Val::JsFn(_) | Val::Closure(..) | Val::VarsProxy(..) => false,
      _ => true,
    })),
    ("Object", "groupBy") => {
      let items = iterate(&arg(args, 0), ps)?;
      let f = arg(args, 1);
      let mut o = Obj::default();
      for (i, it) in items.into_iter().enumerate() {
        let k = js_str(&call(&f, vec![it.clone(), Val::Num(i as f64)])?, ps);
        match o.entry(k).or_insert_with(|| Val::Arr(vec![].into())) {
          Val::Arr(a) => std::rc::Rc::make_mut(&mut a.items).push(it),
          _ => unreachable!(),
        }
      }
      Ok(Val::Obj(js_order(o).into()))
    },
    ("Array", "isArray") => Ok(Val::Bool(matches!(arg(args, 0), Val::Arr(_)))),
    ("Array", "of") => Ok(Val::Arr(args.to_vec().into())),
    ("Array", "from") => {
      let src = arg(args, 0);
      if matches!(src, Val::JsObj(..)) {
        // Consume live iterators in JS so the mapper runs between iterator steps.
        let mut req = vec![Val::Str("arrayFrom".into())];
        req.extend(args.iter().cloned());
        return crate::eval::host_op(&req);
      }
      let items = match &src {
        Val::Obj(o) => {
          let len = o
            .get("length")
            .map(to_number)
            .map(to_integer)
            .unwrap_or(0.0)
            .max(0.0) as usize;
          (0..len)
            .map(|i| o.get(&i.to_string()).cloned().unwrap_or(Val::Undefined))
            .collect()
        },
        Val::Undefined | Val::Null => {
          return type_error(format!(
            "{} is not iterable (cannot read property Symbol(Symbol.iterator))",
            js_str(&src, ps)
          ));
        },
        v => iterate(v, ps).unwrap_or_default(),
      };
      match arg(args, 1) {
        Val::Undefined => Ok(Val::Arr(items.into())),
        f => {
          let mut out = vec![];
          for (i, it) in items.into_iter().enumerate() {
            out.push(call(&f, vec![it, Val::Num(i as f64)])?);
          }
          Ok(Val::Arr(out.into()))
        },
      }
    },
    _ => type_error("func.apply is not a function".into()),
  }
}

/// Values a `for...of` over `v` yields (strings by code point, arrays by element).
fn iterate(v: &Val, ps: ProxyStr) -> Res<Vec<Val>> {
  match v {
    Val::Arr(a) => Ok(a.elements().cloned().collect()),
    Val::Str(s) => Ok(s.chars().map(|c| Val::Str(c.to_string())).collect()),
    v => type_error(format!("{} is not iterable", js_str(v, ps))),
  }
}

fn parse_int(s: &str, radix: &Val) -> f64 {
  let mut t = s.trim_start_matches(is_js_whitespace);
  let mut sign = 1.0;
  if let Some(r) = t.strip_prefix('-') {
    sign = -1.0;
    t = r;
  } else if let Some(r) = t.strip_prefix('+') {
    t = r;
  }
  let mut r = to_int32(to_number(radix));
  let mut strip = true;
  if r != 0 {
    if !(2..=36).contains(&r) {
      return f64::NAN;
    }
    if r != 16 {
      strip = false;
    }
  } else {
    r = 10;
  }
  if strip && (t.starts_with("0x") || t.starts_with("0X")) {
    t = &t[2..];
    r = 16;
  }
  let end = t
    .char_indices()
    .find(|(_, c)| c.to_digit(r as u32).is_none())
    .map_or(t.len(), |(i, _)| i);
  if end == 0 {
    return f64::NAN;
  }
  sign * crate::value::digits_to_f64(&t[..end], r as u32)
}

fn to_fixed(x: f64, digits: &Val) -> Res<String> {
  let f = to_integer(to_number(digits));
  if !(0.0..=100.0).contains(&f) {
    return type_error("toFixed() digits argument must be between 0 and 100".into());
  }
  if !x.is_finite() || x.abs() >= 1e21 {
    return Ok(to_js_string(x));
  }
  let f = f as usize;
  let neg = x < 0.0;
  // Round the exact decimal expansion half up, as JS does (Rust rounds ties to even).
  let exact = format!("{:.1100}", x.abs());
  let (ip, fp) = exact.split_once('.').unwrap();
  let mut digits: Vec<u8> = format!("{ip}{}", &fp[..f]).into_bytes();
  if fp.as_bytes()[f] >= b'5' {
    let mut i = digits.len();
    loop {
      if i == 0 {
        digits.insert(0, b'1');
        break;
      }
      i -= 1;
      if digits[i] == b'9' {
        digits[i] = b'0';
      } else {
        digits[i] += 1;
        break;
      }
    }
  }
  let int_len = digits.len() - f;
  let mut s = String::from_utf8(digits[..int_len].to_vec()).unwrap();
  if f > 0 {
    s.push('.');
    s.push_str(std::str::from_utf8(&digits[int_len..]).unwrap());
  }
  if neg {
    s.insert(0, '-');
  }
  Ok(s)
}

/// `Number.prototype.toString(radix)` as V8's `DoubleToRadixCString`, so fractions match Node.
fn radix_string(x: f64, radix: u32) -> String {
  if radix == 10 || !x.is_finite() {
    return to_js_string(x);
  }
  fn next_up(v: f64) -> f64 {
    if v.is_infinite() {
      v
    } else {
      f64::from_bits(v.to_bits() + 1)
    }
  }
  // `Double(v).Exponent()`: the power of two of the 53-bit significand.
  fn exponent(v: f64) -> i32 {
    let biased = ((v.to_bits() >> 52) & 0x7ff) as i32;
    if biased == 0 { -1074 } else { biased - 1075 }
  }
  let digit_char = |d: u32| std::char::from_digit(d, radix).unwrap();
  let r = f64::from(radix);
  let neg = x < 0.0;
  let value = x.abs();
  let mut integer = value.floor();
  let mut fraction = value - integer;
  let mut delta = (0.5 * (next_up(value) - value)).max(next_up(0.0));
  let mut frac_digits: Vec<u32> = vec![];
  if fraction >= delta {
    loop {
      fraction *= r;
      delta *= r;
      let digit = fraction as u32;
      frac_digits.push(digit);
      fraction -= f64::from(digit);
      if (fraction > 0.5 || (fraction == 0.5 && digit & 1 == 1)) && fraction + delta > 1.0 {
        // Round up, carrying through the digits already written.
        loop {
          match frac_digits.pop() {
            None => {
              integer += 1.0;
              break;
            },
            Some(d) if d + 1 < radix => {
              frac_digits.push(d + 1);
              break;
            },
            Some(_) => {},
          }
        }
        break;
      }
      if fraction < delta {
        break;
      }
    }
  }
  let mut int_digits: Vec<char> = vec![];
  while exponent(integer / r) > 0 {
    integer /= r;
    int_digits.push('0');
  }
  loop {
    let rem = integer % r;
    int_digits.push(digit_char(rem as u32));
    integer = (integer - rem) / r;
    if integer <= 0.0 {
      break;
    }
  }
  let mut out = String::new();
  if neg {
    out.push('-');
  }
  out.extend(int_digits.iter().rev());
  if !frac_digits.is_empty() {
    out.push('.');
    out.extend(frac_digits.into_iter().map(digit_char));
  }
  out
}

const STRING_METHODS: &[&str] = &[
  "at",
  "isWellFormed",
  "toWellFormed",
  "charAt",
  "charCodeAt",
  "codePointAt",
  "concat",
  "endsWith",
  "includes",
  "indexOf",
  "lastIndexOf",
  "match",
  "padEnd",
  "padStart",
  "repeat",
  "replace",
  "replaceAll",
  "search",
  "slice",
  "split",
  "startsWith",
  "substr",
  "substring",
  "toLowerCase",
  "toString",
  "toUpperCase",
  "toLocaleLowerCase",
  "toLocaleUpperCase",
  "trim",
  "trimEnd",
  "trimStart",
  "trimLeft",
  "normalize",
  "trimRight",
  "valueOf",
];
const ARRAY_METHODS: &[&str] = &[
  "at",
  "concat",
  "copyWithin",
  "every",
  "filter",
  "find",
  "findIndex",
  "findLast",
  "findLastIndex",
  "flat",
  "flatMap",
  "forEach",
  "includes",
  "indexOf",
  "join",
  "lastIndexOf",
  "map",
  "reduce",
  "reduceRight",
  "reverse",
  "slice",
  "some",
  "splice",
  "toReversed",
  "toSpliced",
  "with",
  "toString",
  "push",
  "pop",
  "shift",
  "unshift",
  "fill",
  "sort",
  "toSorted",
];
const NUMBER_METHODS: &[&str] = &["toFixed", "toString", "valueOf", "toPrecision"];
const OBJECT_METHODS: &[&str] = &["toString", "valueOf", "hasOwnProperty"];

/// True when `this[name]` is a built-in method in JS.
pub fn has_method(this: &Val, name: &str) -> bool {
  match this {
    // ASCII text compares natively and other text in the host (`host_string_method`).
    Val::Str(_) if name == "localeCompare" => true,
    Val::Str(_) => {
      (STRING_METHODS.contains(&name) && host_has("String.prototype", name))
        || OBJECT_METHODS.contains(&name)
    },
    Val::Arr(_) => {
      (ARRAY_METHODS.contains(&name) && host_has("Array.prototype", name))
        || OBJECT_METHODS.contains(&name)
    },
    Val::Num(_) => NUMBER_METHODS.contains(&name) || OBJECT_METHODS.contains(&name),
    Val::Bool(_) => matches!(name, "toString" | "valueOf" | "hasOwnProperty"),
    Val::Closure(..) => matches!(name, "call" | "apply" | "bind") || OBJECT_METHODS.contains(&name),
    Val::Obj(o) => !o.contains_key(name) && OBJECT_METHODS.contains(&name),
    _ => false,
  }
}

/// `Number.prototype` methods throw with `this` undefined. Babel binds `this` only for strings.
pub fn unbound_number_method(name: &str) -> String {
  format!("Number.prototype.{name} requires that 'this' be a Number")
}

pub fn call_method(this: &Val, name: &str, args: &[Val], call: CallFn, ps: ProxyStr) -> Res<Val> {
  match this {
    Val::Str(s)
      if matches!(
        name,
        "match" | "search" | "toLocaleUpperCase" | "toLocaleLowerCase"
      ) || (matches!(args.first(), Some(Val::JsObj(..)))
        && matches!(
          name,
          "replace" | "replaceAll" | "split" | "includes" | "startsWith" | "endsWith"
        )) =>
    {
      host_string_method(name, s, args)
        .unwrap_or_else(|| type_error(format!("{name}() needs the host")))
    },
    Val::Str(s) if name == "localeCompare" => {
      let that = js_str(&arg(args, 0), ps);
      if !s.is_ascii() || !that.is_ascii() || args.len() > 1 {
        // ICU's collation: the host compares.
        return match host_string_method(name, s, args) {
          Some(r) => r,
          None => type_error("localeCompare() of non-ASCII text needs the host".into()),
        };
      }
      Ok(Val::Num(f64::from(ascii_locale_compare(s, &that) as i8)))
    },
    Val::Str(s) if matches!(name, "replace" | "replaceAll") => {
      replace(s, name == "replaceAll", args, call, ps)
    },
    Val::Str(s) if STRING_METHODS.contains(&name) => string_method(s, name, args, ps),
    Val::Arr(a) if ARRAY_METHODS.contains(&name) => array_method(a, name, args, call, ps),
    Val::Num(n) if NUMBER_METHODS.contains(&name) => number_method(*n, name, args),
    Val::Bool(b) if name == "toString" => Ok(Val::Str(b.to_string())),
    _ => match name {
      "toString" => Ok(Val::Str(js_str(this, ps))),
      "valueOf" => Ok(this.clone()),
      "hasOwnProperty" => {
        let key = js_str(&arg(args, 0), ps);
        Ok(Val::Bool(has_own(this, &key)?))
      },
      _ => type_error(format!("this.{name} is not a function")),
    },
  }
}

fn number_method(n: f64, name: &str, args: &[Val]) -> Res<Val> {
  Ok(Val::Str(match name {
    "toFixed" => to_fixed(n, &arg(args, 0))?,
    "toString" => {
      let r = match arg(args, 0) {
        Val::Undefined => 10,
        v => to_integer(to_number(&v)) as i64,
      };
      if !(2..=36).contains(&r) {
        return type_error("toString() radix must be between 2 and 36".into());
      }
      radix_string(n, r as u32)
    },
    "toPrecision" => match arg(args, 0) {
      Val::Undefined => to_js_string(n),
      p => {
        // The spec returns NaN and Infinity before it checks the precision.
        let p = to_integer(to_number(&p));
        if !n.is_finite() {
          return Ok(Val::Str(to_js_string(n)));
        }
        if !(1.0..=100.0).contains(&p) {
          return type_error("toPrecision() argument must be between 1 and 100".into());
        }
        to_precision(n, p as usize)
      },
    },
    _ => return Ok(Val::Num(n)),
  }))
}

/// `Number.prototype.toPrecision(p)`. Rounds the exact value, ties to the larger digit string.
fn to_precision(x: f64, p: usize) -> String {
  let neg = x < 0.0;
  let (digits, e): (Vec<u8>, i32) = if x == 0.0 {
    (vec![b'0'; p], 0)
  } else {
    // Exact expansion: no double needs more than 767 significant digits.
    let s = format!("{:.1100e}", x.abs());
    let (m, ex) = s.split_once('e').unwrap();
    let all: Vec<u8> = m.bytes().filter(u8::is_ascii_digit).collect();
    let mut d = all[..p].to_vec();
    let mut e: i32 = ex.parse().unwrap();
    if all[p] >= b'5' {
      let mut i = p;
      loop {
        if i == 0 {
          d.insert(0, b'1');
          d.truncate(p);
          e += 1;
          break;
        }
        i -= 1;
        if d[i] == b'9' {
          d[i] = b'0';
        } else {
          d[i] += 1;
          break;
        }
      }
    }
    (d, e)
  };
  let m = String::from_utf8(digits).unwrap();
  let body = if e < -6 || e >= p as i32 {
    let mut s = m[..1].to_string();
    if p > 1 {
      s.push('.');
      s.push_str(&m[1..]);
    }
    format!("{s}e{}{}", if e < 0 { '-' } else { '+' }, e.abs())
  } else if e >= 0 {
    let k = e as usize + 1;
    if p > k {
      format!("{}.{}", &m[..k], &m[k..])
    } else {
      m
    }
  } else {
    format!("0.{}{m}", "0".repeat((-(e + 1)) as usize))
  };
  if neg { format!("-{body}") } else { body }
}

/// ICU root collation (Node's en-US `localeCompare`) restricted to ASCII.
fn ascii_locale_compare(a: &str, b: &str) -> std::cmp::Ordering {
  const ORDER: &[u8] =
    b"\t\n\x0b\x0c\r _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$0123456789abcdefghijklmnopqrstuvwxyz";
  let weights = |s: &str| -> Vec<(u8, u8)> {
    s.bytes()
      .filter_map(|c| {
        let lower = c.to_ascii_lowercase();
        let primary = ORDER.iter().position(|&o| o == lower)? as u8;
        Some((primary, u8::from(c.is_ascii_uppercase())))
      })
      .collect()
  };
  let (wa, wb) = (weights(a), weights(b));
  let primary = wa.iter().map(|w| w.0).cmp(wb.iter().map(|w| w.0));
  primary.then_with(|| wa.iter().map(|w| w.1).cmp(wb.iter().map(|w| w.1)))
}

/// String patterns match non-overlapping UTF-16 sequences. An empty pattern also
/// matches between the two halves of a surrogate pair and after the last unit.
fn replace(s: &str, all: bool, args: &[Val], call: CallFn, ps: ProxyStr) -> Res<Val> {
  let input = utf16(s);
  let pattern = js_str(&arg(args, 0), ps);
  let needle = utf16(&pattern);
  let replacement = arg(args, 1);
  let template = (!replacement.is_fn()).then(|| utf16(&js_str(&replacement, ps)));
  let mut out = Vec::with_capacity(input.len());
  let mut last = 0;
  let mut from = 0;
  while let Some(i) = (from..=input.len()).find(|&i| input[i..].starts_with(&needle)) {
    out.extend_from_slice(&input[last..i]);
    last = i + needle.len();
    if let Some(rep) = &template {
      expand_replacement(&mut out, rep, &input, i, last)?;
    } else {
      let result = call(
        &replacement,
        vec![
          Val::Str(pattern.clone()),
          Val::Num(i as f64),
          Val::Str(s.to_string()),
        ],
      )?;
      out.extend(stylex_css::utils::lone::units(&js_str(&result, ps)));
    }
    check_len(out.len() as f64)?;
    if !all {
      break;
    }
    from = i + needle.len().max(1);
  }
  out.extend_from_slice(&input[last..]);
  check_len(out.len() as f64)?;
  Ok(Val::Str(from16(&out)))
}

/// String patterns have no capture groups. Prefix and suffix refer to the original input.
fn expand_replacement(
  out: &mut Vec<u16>,
  rep: &[u16],
  input: &[u16],
  start: usize,
  end: usize,
) -> Res<()> {
  let mut i = 0;
  while i < rep.len() {
    if rep[i] == u16::from(b'$') && i + 1 < rep.len() {
      let part = match u8::try_from(rep[i + 1]) {
        Ok(b'$') => &rep[i..i + 1],
        Ok(b'&') => &input[start..end],
        Ok(b'`') => &input[..start],
        Ok(b'\'') => &input[end..],
        _ => {
          out.push(rep[i]);
          i += 1;
          continue;
        },
      };
      check_len((out.len() + part.len()) as f64)?;
      out.extend_from_slice(part);
      i += 2;
    } else {
      out.push(rep[i]);
      i += 1;
    }
  }
  Ok(())
}

fn string_method(s: &str, name: &str, args: &[Val], ps: ProxyStr) -> Res<Val> {
  let u = utf16(s);
  let len = u.len();
  let str_arg = |i: usize| js_str(&arg(args, i), ps);
  Ok(match name {
    "toString" | "valueOf" => Val::Str(s.to_string()),
    "toUpperCase" => Val::Str(s.to_uppercase()),
    "toLowerCase" => Val::Str(s.to_lowercase()),
    "trim" => Val::Str(s.trim_matches(is_js_whitespace).to_string()),
    // Every normalization form leaves ASCII as it is.
    "normalize" => {
      let form = match arg(args, 0) {
        Val::Undefined => "NFC".to_string(),
        v => js_str(&v, ps),
      };
      if !matches!(form.as_str(), "NFC" | "NFD" | "NFKC" | "NFKD") {
        return Err(thrown(
          "The normalization form should be one of NFC, NFD, NFKC, NFKD.".into(),
        ));
      }
      // NFC leaves Latin-1 as it is. Other forms and text need Unicode tables from the host.
      let latin1 = s.chars().all(|c| (c as u32) < 0x100);
      if !(s.is_ascii() || (latin1 && form == "NFC")) {
        return match host_string_method(name, s, &[Val::Str(form)]) {
          Some(r) => r,
          None => type_error("normalize() of non-ASCII text needs the host".into()),
        };
      }
      Val::Str(s.to_string())
    },
    // `trimLeft` and `trimRight` are Annex B aliases of `trimStart` and `trimEnd`.
    "trimStart" | "trimLeft" => Val::Str(s.trim_start_matches(is_js_whitespace).to_string()),
    "trimEnd" | "trimRight" => Val::Str(s.trim_end_matches(is_js_whitespace).to_string()),
    "isWellFormed" => Val::Bool(char::decode_utf16(u.iter().copied()).all(|r| r.is_ok())),
    "toWellFormed" => Val::Str(
      char::decode_utf16(u.iter().copied())
        .map(|r| r.unwrap_or('\u{FFFD}'))
        .collect(),
    ),
    "at" => {
      let i = to_integer(num(args, 0));
      let i = if i < 0.0 { len as f64 + i } else { i };
      if i < 0.0 || i >= len as f64 {
        Val::Undefined
      } else {
        Val::Str(from16(&u[i as usize..i as usize + 1]))
      }
    },
    "charAt" => {
      let i = to_integer(num(args, 0));
      if i < 0.0 || i >= len as f64 {
        Val::Str(String::new())
      } else {
        Val::Str(from16(&u[i as usize..i as usize + 1]))
      }
    },
    "charCodeAt" => {
      let i = to_integer(num(args, 0));
      if i < 0.0 || i >= len as f64 {
        Val::Num(f64::NAN)
      } else {
        Val::Num(f64::from(u[i as usize]))
      }
    },
    "codePointAt" => {
      let i = to_integer(num(args, 0));
      if i < 0.0 || i >= len as f64 {
        Val::Undefined
      } else {
        let i = i as usize;
        let c = char::decode_utf16(u[i..].iter().copied()).next().unwrap();
        Val::Num(match c {
          Ok(c) => f64::from(c as u32),
          Err(e) => f64::from(e.unpaired_surrogate()),
        })
      }
    },
    "concat" => {
      let parts: Vec<String> = args.iter().map(|a| js_str(a, ps)).collect();
      check_joined_len(std::iter::once(s).chain(parts.iter().map(String::as_str)))?;
      let mut out = s.to_string();
      for p in &parts {
        out.push_str(p);
      }
      Val::joined(out)
    },
    "includes" | "startsWith" | "endsWith" | "indexOf" | "lastIndexOf" => {
      let needle = utf16(&str_arg(0));
      let find = |from: usize| -> Option<usize> {
        (from..=len).find(|&i| i + needle.len() <= len && u[i..i + needle.len()] == needle[..])
      };
      match name {
        "includes" => Val::Bool(find(rel_pos(&arg(args, 1), len)).is_some()),
        "indexOf" => Val::Num(
          find(rel_pos(&arg(args, 1), len))
            .map(|i| i as f64)
            .unwrap_or(-1.0),
        ),
        "lastIndexOf" => {
          let n = to_number(&arg(args, 1));
          let start = if n.is_nan() {
            len
          } else {
            to_integer(n).clamp(0.0, len as f64) as usize
          };
          let mut best = -1.0;
          for i in 0..=start.min(len) {
            if i + needle.len() <= len && u[i..i + needle.len()] == needle[..] {
              best = i as f64;
            }
          }
          Val::Num(best)
        },
        "startsWith" => {
          let p = rel_pos(&arg(args, 1), len);
          Val::Bool(p + needle.len() <= len && u[p..p + needle.len()] == needle[..])
        },
        _ => {
          let end = match arg(args, 1) {
            Val::Undefined => len,
            v => to_integer(to_number(&v)).clamp(0.0, len as f64) as usize,
          };
          Val::Bool(end >= needle.len() && u[end - needle.len()..end] == needle[..])
        },
      }
    },
    "padStart" | "padEnd" => {
      let target_f = to_integer(num(args, 0)).max(0.0);
      let fill = match arg(args, 1) {
        Val::Undefined => vec![b' ' as u16],
        v => utf16(&js_str(&v, ps)),
      };
      if target_f <= len as f64 || fill.is_empty() {
        Val::Str(s.to_string())
      } else {
        check_len(target_f)?;
        let target = target_f as usize;
        let pad: Vec<u16> = fill.iter().copied().cycle().take(target - len).collect();
        let mut out = vec![];
        if name == "padStart" {
          out.extend(&pad);
          out.extend(&u);
        } else {
          out.extend(&u);
          out.extend(&pad);
        }
        Val::Str(from16(&out))
      }
    },
    "repeat" => {
      let n = to_integer(num(args, 0));
      if n < 0.0 || n.is_infinite() {
        return type_error(format!(
          "Invalid count value: {}",
          js_str(&arg(args, 0), ps)
        ));
      }
      check_len(n * len as f64)?;
      Val::joined(s.repeat(n as usize))
    },
    "slice" => {
      let a = rel_index(&arg(args, 0), len, 0.0);
      let b = rel_index(&arg(args, 1), len, len as f64);
      Val::Str(if a < b {
        from16(&u[a..b])
      } else {
        String::new()
      })
    },
    "substring" => {
      let clamp = |v: Val, d: usize| match v {
        Val::Undefined => d,
        v => to_integer(to_number(&v)).clamp(0.0, len as f64) as usize,
      };
      let a = clamp(arg(args, 0), 0);
      let b = clamp(arg(args, 1), len);
      let (a, b) = if a > b { (b, a) } else { (a, b) };
      Val::Str(from16(&u[a..b]))
    },
    "substr" => {
      let a = rel_index(&arg(args, 0), len, 0.0);
      let n = match arg(args, 1) {
        Val::Undefined => len as f64,
        v => to_integer(to_number(&v)),
      };
      let b = (a as f64 + n.max(0.0)).min(len as f64) as usize;
      Val::Str(if a < b {
        from16(&u[a..b])
      } else {
        String::new()
      })
    },
    "split" => {
      let lim = match arg(args, 1) {
        Val::Undefined => u32::MAX,
        v => to_uint32(to_number(&v)),
      } as usize;
      match arg(args, 0) {
        Val::Undefined => Val::Arr(if lim == 0 {
          vec![].into()
        } else {
          vec![Val::Str(s.to_string())].into()
        }),
        sep => {
          // A separator can match just one half of a surrogate pair.
          let sep = utf16(&js_str(&sep, ps));
          let mut parts = Vec::new();
          if sep.is_empty() {
            parts.extend(u.iter().take(lim).map(|c| Val::Str(from16(&[*c]))));
          } else {
            let mut rest = u.as_slice();
            while parts.len() < lim {
              let Some(i) = rest.windows(sep.len()).position(|w| w == sep) else {
                parts.push(Val::Str(from16(rest)));
                break;
              };
              parts.push(Val::Str(from16(&rest[..i])));
              rest = &rest[i + sep.len()..];
            }
          }
          Val::Arr(parts.into())
        },
      }
    },
    _ => return type_error(format!("this.{name} is not a function")),
  })
}

fn rel_pos(v: &Val, len: usize) -> usize {
  match v {
    Val::Undefined => 0,
    v => to_integer(to_number(v)).clamp(0.0, len as f64) as usize,
  }
}

fn array_method(a: &Array, name: &str, args: &[Val], call: CallFn, ps: ProxyStr) -> Res<Val> {
  let len = a.len();
  let f = arg(args, 0);
  let check_fn = |f: &Val| -> Res<()> {
    if f.is_fn() {
      Ok(())
    } else {
      type_error(format!("{} is not a function", js_str(f, ps)))
    }
  };
  let arr = || Val::Arr(a.clone());
  // Methods that return the receiver keep its named properties. Copies only have indices.
  let updated = |items: Vec<Val>| {
    let mut result = Array::from(items);
    if matches!(name, "reverse" | "sort" | "fill" | "copyWithin") {
      result.props = a.props.clone();
    }
    Val::Arr(result)
  };
  let idx = |i: usize| Val::Num(i as f64);
  Ok(match name {
    "toString" => Val::Str(js_str(&arr(), ps)),
    "join" => {
      let sep = match arg(args, 0) {
        Val::Undefined => ",".to_string(),
        v => js_str(&v, ps),
      };
      let parts: Vec<String> = a
        .iter()
        .map(|e| {
          if matches!(e, Val::Hole | Val::Undefined | Val::Null) {
            String::new()
          } else {
            js_str(e, ps)
          }
        })
        .collect();
      let seps = std::iter::repeat_n(sep.as_str(), parts.len().saturating_sub(1));
      check_joined_len(parts.iter().map(String::as_str).chain(seps))?;
      Val::joined(parts.join(&sep))
    },
    "at" => {
      let i = to_integer(num(args, 0));
      let i = if i < 0.0 { len as f64 + i } else { i };
      if i < 0.0 || i >= len as f64 {
        Val::Undefined
      } else {
        a.read(i as usize).clone()
      }
    },
    "includes" => Val::Bool(
      a.elements()
        .skip(rel_index(&arg(args, 1), len, 0.0))
        .any(|e| same_value_zero(e, &f)),
    ),
    "indexOf" => Val::Num(
      a.iter()
        .enumerate()
        .skip(rel_index(&arg(args, 1), len, 0.0))
        .find(|(_, e)| strict_eq(e, &f))
        .map(|(i, _)| i as f64)
        .unwrap_or(-1.0),
    ),
    "lastIndexOf" => {
      // The bound is inclusive. An offset before the first element searches nothing.
      let end = if args.len() < 2 {
        len
      } else {
        let n = to_integer(num(args, 1));
        let i = if n < 0.0 { len as f64 + n } else { n };
        (i + 1.0).clamp(0.0, len as f64) as usize
      };
      Val::Num(
        a[..end]
          .iter()
          .rposition(|e| strict_eq(e, &f))
          .map_or(-1.0, |i| i as f64),
      )
    },
    "slice" => {
      let s = rel_index(&arg(args, 0), len, 0.0);
      let e = rel_index(&arg(args, 1), len, len as f64);
      Val::Arr(if s < e {
        a[s..e].to_vec().into()
      } else {
        vec![].into()
      })
    },
    "concat" => {
      let mut out = a.to_vec();
      for x in args {
        match x {
          Val::Arr(b) => out.extend(b.iter().cloned()),
          v => out.push(v.clone()),
        }
      }
      Val::Arr(out.into())
    },
    "reverse" => updated(a.iter().rev().cloned().collect()),
    "toReversed" => Val::Arr(a.elements().rev().cloned().collect::<Vec<_>>().into()),
    "copyWithin" => {
      let target = rel_index(&f, len, 0.0);
      let start = rel_index(&arg(args, 1), len, 0.0);
      let end = rel_index(&arg(args, 2), len, len as f64);
      let count = end.saturating_sub(start).min(len - target);
      let mut out = a.to_vec();
      out[target..target + count].clone_from_slice(&a[start..start + count]);
      updated(out)
    },
    "splice" | "toSpliced" => {
      let start = rel_index(&f, len, 0.0);
      let skip = match args.len() {
        0 => 0,
        1 => len - start,
        _ => (to_integer(to_number(&args[1])).max(0.0) as usize).min(len - start),
      };
      if name == "splice" {
        return Ok(Val::Arr(a[start..start + skip].to_vec().into()));
      }
      let mut out: Vec<_> = a.elements().take(start).cloned().collect();
      out.extend(args.iter().skip(2).cloned());
      out.extend(a.elements().skip(start + skip).cloned());
      Val::Arr(out.into())
    },
    "with" => {
      let i = to_integer(num(args, 0));
      let i = if i < 0.0 { len as f64 + i } else { i };
      if i < 0.0 || i >= len as f64 {
        return Err(thrown(format!(
          "Invalid index : {}",
          js_str(&arg(args, 0), ps)
        )));
      }
      let mut out: Vec<_> = a.elements().cloned().collect();
      out[i as usize] = arg(args, 1);
      Val::Arr(out.into())
    },
    "flat" => {
      let depth = match arg(args, 0) {
        Val::Undefined => 1.0,
        v => to_integer(to_number(&v)),
      };
      fn flat(a: &[Val], d: f64, out: &mut Vec<Val>) {
        for e in a {
          match e {
            Val::Hole => {},
            Val::Arr(b) if d >= 1.0 => flat(b, d - 1.0, out),
            e => out.push(e.clone()),
          }
        }
      }
      let mut out = vec![];
      flat(a, depth, &mut out);
      Val::Arr(out.into())
    },
    "push" => Val::Num((len + args.len()) as f64),
    "unshift" => Val::Num((len + args.len()) as f64),
    "pop" => a.elements().next_back().cloned().unwrap_or(Val::Undefined),
    "shift" => a.read(0).clone(),
    "fill" => {
      let s = rel_index(&arg(args, 1), len, 0.0);
      let e = rel_index(&arg(args, 2), len, len as f64);
      let mut out = a.to_vec();
      for x in out.iter_mut().take(e).skip(s) {
        *x = arg(args, 0);
      }
      updated(out)
    },
    "sort" | "toSorted" => {
      // sort leaves holes after the undefined values. toSorted reads holes as undefined.
      // Neither kind of slot reaches the comparator.
      let mut out = vec![];
      let mut undef = 0;
      for value in a.iter() {
        match value {
          Val::Hole if name == "sort" => {},
          Val::Undefined | Val::Hole => undef += 1,
          v => out.push(v.clone()),
        }
      }
      if matches!(f, Val::Undefined) {
        out.sort_by_cached_key(|v| utf16(&js_str(v, ps)));
      } else {
        if !f.is_fn() {
          return type_error(format!(
            "The comparison function must be either a function or undefined: {}",
            match &f {
              Val::Obj(_) => "#<Object>".to_string(),
              Val::Arr(_) => "[object Array]".to_string(),
              v => js_str(v, ps),
            }
          ));
        }
        // V8 compares the incoming element to earlier elements and moves it
        // only for a negative result. A boolean comparator never returns one.
        for i in 1..out.len() {
          let mut j = i;
          while j > 0 {
            let r = to_number(&call(&f, vec![out[j].clone(), out[j - 1].clone()])?);
            if r < 0.0 {
              out.swap(j - 1, j);
              j -= 1;
            } else {
              break;
            }
          }
        }
      }
      out.extend(std::iter::repeat_n(Val::Undefined, undef));
      out.resize(len, Val::Hole);
      updated(out)
    },
    "map" | "forEach" | "filter" | "flatMap" | "some" | "every" | "find" | "findIndex"
    | "findLast" | "findLastIndex" => {
      check_fn(&f)?;
      let mut out = vec![];
      let reverse = name.starts_with("findLast");
      let visit_holes = name.starts_with("find");
      for offset in 0..len {
        let i = if reverse { len - 1 - offset } else { offset };
        if !visit_holes && matches!(a[i], Val::Hole) {
          if name == "map" {
            out.push(Val::Hole);
          }
          continue;
        }
        let value = a.read(i);
        let r = call(&f, vec![value.clone(), idx(i), arr()])?;
        match name {
          "map" => out.push(r),
          "flatMap" => match r {
            Val::Arr(b) => out.extend(
              std::rc::Rc::unwrap_or_clone(b.items)
                .into_iter()
                .filter(|v| !matches!(v, Val::Hole)),
            ),
            r => out.push(r),
          },
          "filter" => {
            if r.truthy() {
              out.push(value.clone());
            }
          },
          "some" if r.truthy() => return Ok(Val::Bool(true)),
          "every" if !r.truthy() => return Ok(Val::Bool(false)),
          "find" | "findLast" if r.truthy() => return Ok(value.clone()),
          "findIndex" | "findLastIndex" if r.truthy() => return Ok(idx(i)),
          _ => {},
        }
      }
      match name {
        "map" | "filter" | "flatMap" => Val::Arr(out.into()),
        "some" => Val::Bool(false),
        "every" => Val::Bool(true),
        "findIndex" | "findLastIndex" => Val::Num(-1.0),
        _ => Val::Undefined,
      }
    },
    "reduce" | "reduceRight" => {
      check_fn(&f)?;
      let mut indices = a.indexed();
      let mut it = std::iter::from_fn(|| {
        if name == "reduceRight" {
          indices.next_back()
        } else {
          indices.next()
        }
      });
      let mut acc = if args.len() >= 2 {
        args[1].clone()
      } else {
        match it.next() {
          Some((_, value)) => value.clone(),
          None => return type_error("Reduce of empty array with no initial value".into()),
        }
      };
      for (i, value) in it {
        acc = call(&f, vec![acc, value.clone(), idx(i), arr()])?;
      }
      acc
    },
    _ => return type_error(format!("this.{name} is not a function")),
  })
}

fn same_value_zero(a: &Val, b: &Val) -> bool {
  match (a, b) {
    (Val::Num(x), Val::Num(y)) if x.is_nan() && y.is_nan() => true,
    _ => strict_eq(a, b),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  #[allow(clippy::approx_constant)]
  fn to_fixed_matches_js() {
    let f = |x: f64, d: f64| to_fixed(x, &Val::Num(d)).unwrap();
    assert_eq!(f(1.005, 2.0), "1.00");
    assert_eq!(f(2.5, 0.0), "3");
    assert_eq!(f(-2.5, 0.0), "-3");
    assert_eq!(f(0.5, 0.0), "1");
    assert_eq!(f(1.45, 1.0), "1.4");
    assert_eq!(f(3.14159, 2.0), "3.14");
    assert_eq!(f(-0.0001, 2.0), "-0.00");
    assert_eq!(f(-0.0, 2.0), "0.00");
    assert_eq!(f(9.995, 2.0), "9.99");
    assert_eq!(f(99.5, 0.0), "100");
  }

  #[test]
  fn parse_int_matches_js() {
    assert_eq!(parse_int("ff", &Val::Num(16.0)), 255.0);
    assert_eq!(parse_int("0x1f", &Val::Undefined), 31.0);
    assert_eq!(parse_int("  -12px", &Val::Undefined), -12.0);
    assert!(parse_int("px", &Val::Undefined).is_nan());
  }

  #[test]
  fn radix_strings() {
    assert_eq!(radix_string(255.0, 16), "ff");
    assert_eq!(radix_string(-8.0, 2), "-1000");
    assert_eq!(radix_string(0.5, 2), "0.1");
    assert_eq!(radix_string(0.1, 3), "0.0022002200220022002200220022002201");
  }

  #[test]
  fn joined_strings_past_v8s_limit_throw_invalid_string_length() {
    let half = "x".repeat(268_435_444);
    assert!(check_joined_len([half.as_str(), half.as_str()].into_iter()).is_ok());
    let err = check_joined_len([half.as_str(), half.as_str(), "x"].into_iter()).unwrap_err();
    assert_eq!(err.msg, "Invalid string length");
    // Past the limit in bytes, but not in UTF-16 units.
    let wide = "\u{e9}".repeat(200_000_000);
    assert!(check_joined_len([wide.as_str()].into_iter()).is_ok());
  }
}
