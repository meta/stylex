//! The JS built-ins Babel's evaluator can reach: `VALID_CALLEES` (String, Number, Math, Object,
//! Array) with their allowed static methods, and prototype methods on evaluated strings,
//! numbers, arrays and objects (`'a'.toUpperCase()`, `[1, 2].map(f)`). Babel runs these in
//! Node, so results follow JS semantics, including the TypeErrors Node throws. Owner: evaluator.

use stylex_utils::number::{is_js_whitespace, parse_js_float, to_js_string};

use crate::diagnostics::{Res, StxErr};
use crate::value::{
  Obj, Val, js_order, js_pow, js_str, same_value, strict_eq, to_int32, to_number, to_uint32,
};

pub type ProxyStr<'x> = &'x dyn Fn(&str, &str) -> String;
/// Calls a function value (a closure or a host function) with arguments.
pub type CallFn<'x> = &'x mut dyn FnMut(&Val, Vec<Val>) -> Res<Val>;

/// An error Node throws while Babel evaluates (a TypeError, a closure's deopt): a plain error
/// with no code frame.
pub fn thrown(msg: String) -> StxErr {
  StxErr {
    msg,
    span: Some(crate::diagnostics::NO_FRAME),
  }
}

pub fn type_error<T>(msg: String) -> Res<T> {
  Err(thrown(msg))
}

/// V8's longest string (`String::kMaxLength`). Longer results throw `Invalid string length`.
const MAX_STRING_LENGTH: f64 = 536870888.0;

fn check_len(n: f64) -> Res<()> {
  if n > MAX_STRING_LENGTH {
    return Err(StxErr {
      msg: "Invalid string length".into(),
      span: Some(crate::diagnostics::NO_FRAME),
    });
  }
  Ok(())
}

/// Throws V8's `Invalid string length` when `parts` joined would pass V8's longest string, as
/// Babel's evaluation does, before anything is copied. UTF-16 units never outnumber UTF-8
/// bytes, so units are counted only past the limit in bytes.
pub(crate) fn check_joined_len<'s>(parts: impl Iterator<Item = &'s str> + Clone) -> Res<()> {
  let bytes: usize = parts.clone().map(str::len).sum();
  if bytes as f64 <= MAX_STRING_LENGTH {
    return Ok(());
  }
  check_len(
    parts
      .map(|p| stylex_utils::lone::units(p).count())
      .sum::<usize>() as f64,
  )
}

pub const VALID_CALLEES: [&str; 5] = ["String", "Number", "Math", "Object", "Array"];

/// Built-ins the host Node lacks, as `String.prototype.isWellFormed` or `Math.f16round`
/// (Node 18 has no `isWellFormed`, Node 22 no `f16round`). Babel evaluates in that Node, and a
/// call to a missing method deopts. js/index.js sets it at load from `builtin_names`.
static MISSING: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());
static ANY_MISSING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_missing_builtins(names: Vec<String>) {
  ANY_MISSING.store(!names.is_empty(), std::sync::atomic::Ordering::Relaxed);
  *MISSING.write().unwrap() = names;
}

/// Whether the host has `owner.name` (`owner` is `Math`, `String.prototype`, ...).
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

/// Every built-in the evaluator may call, named as `builtin_names` gives them to js/index.js.
pub fn builtin_names() -> Vec<String> {
  let mut out = vec![];
  for callee in VALID_CALLEES {
    out.extend(
      callee_methods(callee)
        .iter()
        .map(|m| format!("{callee}.{m}")),
    );
  }
  for (owner, list) in [
    ("String.prototype", STRING_METHODS),
    ("Array.prototype", ARRAY_METHODS),
    ("Number.prototype", NUMBER_METHODS),
    ("Object.prototype", OBJECT_METHODS),
  ] {
    out.extend(list.iter().map(|m| format!("{owner}.{m}")));
  }
  out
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

/// The `Math` functions V8 computes with its fdlibm ports (`crate::ieee754`). Their last digit
/// depends on how the host Node was compiled: Node's macOS arm64 build contracts multiplies and
/// adds into fused ones, and so does a GCC build with FMA. js/index.js runs `MATH_PROBES` at
/// load (`set_math_results`), and when the ports give other answers, folding asks that Node.
pub const HOST_MATH_FNS: [&str; 20] = [
  "acos", "acosh", "asin", "asinh", "atan", "atan2", "atanh", "cbrt", "cos", "cosh", "exp",
  "expm1", "log", "log10", "log1p", "log2", "sin", "sinh", "tan", "tanh",
];

static MATH_VIA_HOST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Inputs where fused builds of V8's fdlibm round differently from plain ones (seen on macOS
/// arm64 and on a GCC build with FMA contraction).
pub const MATH_PROBES: [(&str, f64, f64); 11] = [
  ("cos", 432.4793961414104, 0.0),
  ("tan", -0.5405037078377901, 0.0),
  ("asin", -0.4894529483520671, 0.0),
  ("log1p", 0.5047234789070592, 0.0),
  ("exp", 5.8900132567797385, 0.0),
  ("sin", 351.10156314498477, 0.0),
  ("log10", 4.709829090357662, 0.0),
  ("asinh", -0.3036814240308989, 0.0),
  ("expm1", 0.999999842921702, 0.0),
  ("cosh", 5.8900132567797385, 0.0),
  ("tan", 0.9999995766312844, 0.0),
];

/// What the ports give on `MATH_PROBES`.
fn port_math(name: &str, x: f64, y: f64) -> f64 {
  use crate::ieee754 as m;
  match name {
    "acos" => m::acos(x),
    "acosh" => m::acosh(x),
    "asin" => m::asin(x),
    "asinh" => m::asinh(x),
    "atan" => m::atan(x),
    "atan2" => m::atan2(x, y),
    "atanh" => m::atanh(x),
    "cbrt" => m::cbrt(x),
    "cos" => m::cos(x),
    "cosh" => m::cosh(x),
    "exp" => m::exp(x),
    "expm1" => m::expm1(x),
    "log" => m::log(x),
    "log10" => m::log10(x),
    "log1p" => m::log1p(x),
    "log2" => m::log2(x),
    "sin" => m::sin(x),
    "sinh" => m::sinh(x),
    "tan" => m::tan(x),
    "tanh" => m::tanh(x),
    _ => f64::NAN,
  }
}

/// Whether `results` (the host's answers on `MATH_PROBES`) are the ports' answers.
pub fn math_results_match(results: &[f64]) -> bool {
  results.len() == MATH_PROBES.len()
    && MATH_PROBES
      .iter()
      .zip(results)
      .all(|(&(f, x, y), r)| port_math(f, x, y).to_bits() == r.to_bits())
}

/// Whether Math calls fold with the host Node (`host_math`) instead of the ports.
pub fn set_math_via_host(on: bool) {
  MATH_VIA_HOST.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// `Math[name](...args)` in the host Node (js/index.js), `None` without one.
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
  stylex_utils::lone::units(s).collect()
}

/// Lone surrogates survive (`stylex_utils::lone`).
fn from16(u: &[u16]) -> String {
  stylex_utils::lone::from_units(u)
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
    Val::Arr(a) => a
      .iter()
      .enumerate()
      .map(|(i, v)| (i.to_string(), v.clone()))
      .collect(),
    Val::Str(s) => utf16(s)
      .iter()
      .enumerate()
      .map(|(i, u)| (i.to_string(), Val::Str(from16(&[*u]))))
      .collect(),
    _ => vec![],
  })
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
  // The binary exponent, from the bits: a host `log2` can round up just below a power of two.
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
          Val::Arr(vec![Val::Undefined; *n as usize].into())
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
  if obj == "Math"
    && HOST_MATH_FNS.contains(&method)
    && MATH_VIA_HOST.load(std::sync::atomic::Ordering::Relaxed)
  {
    let arity = if method == "atan2" { 2 } else { 1 };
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
      Ok(Val::Str(s))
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
    ("Math", "acos") => math1(crate::ieee754::acos),
    ("Math", "acosh") => math1(crate::ieee754::acosh),
    ("Math", "asin") => math1(crate::ieee754::asin),
    ("Math", "asinh") => math1(crate::ieee754::asinh),
    ("Math", "atan") => math1(crate::ieee754::atan),
    ("Math", "atanh") => math1(crate::ieee754::atanh),
    ("Math", "cbrt") => math1(crate::ieee754::cbrt),
    ("Math", "ceil") => math1(f64::ceil),
    ("Math", "cos") => math1(crate::ieee754::cos),
    ("Math", "cosh") => math1(crate::ieee754::cosh),
    ("Math", "exp") => math1(crate::ieee754::exp),
    ("Math", "expm1") => math1(crate::ieee754::expm1),
    ("Math", "floor") => math1(f64::floor),
    ("Math", "log") => math1(crate::ieee754::log),
    ("Math", "log10") => math1(crate::ieee754::log10),
    ("Math", "log1p") => math1(crate::ieee754::log1p),
    ("Math", "log2") => math1(crate::ieee754::log2),
    ("Math", "sin") => math1(crate::ieee754::sin),
    ("Math", "sinh") => math1(crate::ieee754::sinh),
    ("Math", "sqrt") => math1(f64::sqrt),
    ("Math", "tan") => math1(crate::ieee754::tan),
    ("Math", "tanh") => math1(crate::ieee754::tanh),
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
    ("Math", "atan2") => Ok(Val::Num(crate::ieee754::atan2(num(args, 0), num(args, 1)))),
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
          Val::Arr(_) | Val::Str(_) => keys.push(Val::Str("length".into())),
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
      for it in std::rc::Rc::unwrap_or_clone(items) {
        let (k, v) = match &it {
          Val::Arr(kv) => (
            kv.first().cloned().unwrap_or(Val::Undefined),
            kv.get(1).cloned().unwrap_or(Val::Undefined),
          ),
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
      let entries = own_entries(&arg(args, 0), "")?;
      let key = js_str(&arg(args, 1), ps);
      Ok(Val::Bool(
        entries.iter().any(|(k, _)| *k == key)
          || (key == "length" && matches!(arg(args, 0), Val::Arr(_) | Val::Str(_))),
      ))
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
          Val::Arr(a) => std::rc::Rc::make_mut(a).push(it),
          _ => unreachable!(),
        }
      }
      Ok(Val::Obj(js_order(o).into()))
    },
    ("Array", "isArray") => Ok(Val::Bool(matches!(arg(args, 0), Val::Arr(_)))),
    ("Array", "of") => Ok(Val::Arr(args.to_vec().into())),
    ("Array", "from") => {
      let src = arg(args, 0);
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
    Val::Arr(a) => Ok(a.to_vec()),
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

/// `Number.prototype.toFixed`.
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

/// `Number.prototype.toString(radix)`: V8's `DoubleToRadixCString`, so fractions get the digits
/// Node prints (as many as the double's precision, rounded half to even, with carry).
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
  "padEnd",
  "padStart",
  "repeat",
  "replace",
  "replaceAll",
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
    // `localeCompare` on ASCII text only: other text needs ICU's collation tables (A24).
    Val::Str(s) if name == "localeCompare" => s.is_ascii(),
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
    Val::Obj(o) => !o.contains_key(name) && OBJECT_METHODS.contains(&name),
    _ => false,
  }
}

/// `Number.prototype` methods called with `this` undefined throw, as `(1.5).toFixed(1)` does
/// in Babel (it only binds `this` for string literals).
pub fn unbound_number_method(name: &str) -> String {
  format!("Number.prototype.{name} requires that 'this' be a Number")
}

pub fn call_method(this: &Val, name: &str, args: &[Val], call: CallFn, ps: ProxyStr) -> Res<Val> {
  match this {
    Val::Str(s) if name == "localeCompare" => {
      let that = js_str(&arg(args, 0), ps);
      if !that.is_ascii() || args.len() > 1 {
        return type_error(
          "localeCompare() of non-ASCII text or with locales is not supported".into(),
        );
      }
      Ok(Val::Num(f64::from(ascii_locale_compare(s, &that) as i8)))
    },
    // `s.replace(pattern, fn)`: Babel calls the function with (match, offset, string).
    Val::Str(s) if matches!(name, "replace" | "replaceAll") && arg(args, 1).is_fn() => {
      replace_with_fn(
        s,
        name == "replaceAll",
        &js_str(&arg(args, 0), ps),
        &arg(args, 1),
        call,
        ps,
      )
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
        Ok(Val::Bool(
          own_entries(this, "")?.iter().any(|(k, _)| *k == key),
        ))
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

/// `Number.prototype.toPrecision(p)` per the spec: round the exact decimal value to `p`
/// significant digits, ties to the larger digit string.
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

/// ICU's root collation (Node's `localeCompare` in en-US) restricted to ASCII: controls are
/// ignorable; whitespace, punctuation and symbols sort before digits, digits before letters;
/// letters compare without case first (primary), then lowercase before uppercase (tertiary).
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

fn replace_with_fn(s: &str, all: bool, pat: &str, f: &Val, call: CallFn, ps: ProxyStr) -> Res<Val> {
  // Byte offsets of the matches: every position for an empty pattern, non-overlapping otherwise.
  let mut at: Vec<usize> = vec![];
  if pat.is_empty() {
    at.extend(s.char_indices().map(|(i, _)| i));
    at.push(s.len());
  } else {
    let mut from = 0;
    while let Some(i) = s[from..].find(pat) {
      at.push(from + i);
      from += i + pat.len();
      if !all {
        break;
      }
    }
  }
  if !all {
    at.truncate(1);
  }
  let mut out = String::new();
  let mut last = 0;
  for i in at {
    out.push_str(&s[last..i]);
    let offset = s[..i].encode_utf16().count() as f64;
    let r = call(
      f,
      vec![
        Val::Str(pat.to_string()),
        Val::Num(offset),
        Val::Str(s.to_string()),
      ],
    )?;
    out.push_str(&js_str(&r, ps));
    last = i + pat.len();
  }
  out.push_str(&s[last..]);
  Ok(Val::Str(out))
}

fn string_method(s: &str, name: &str, args: &[Val], ps: ProxyStr) -> Res<Val> {
  let u = utf16(s);
  let len = u.len();
  let str_arg = |i: usize| js_str(&arg(args, i), ps);
  Ok(match name {
    "toString" | "valueOf" => Val::Str(s.to_string()),
    "toUpperCase" | "toLocaleUpperCase" => Val::Str(s.to_uppercase()),
    "toLowerCase" | "toLocaleLowerCase" => Val::Str(s.to_lowercase()),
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
      // Latin-1 text has no combining marks, so NFC leaves it as it is; other forms and other
      // text need Unicode's tables (A24).
      let latin1 = s.chars().all(|c| (c as u32) < 0x100);
      if !(s.is_ascii() || (latin1 && form == "NFC")) {
        return type_error("normalize() of non-ASCII text is not supported".into());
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
      Val::Str(out)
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
      Val::Str(s.repeat(n as usize))
    },
    "replace" | "replaceAll" => {
      let pat = str_arg(0);
      let rep = arg(args, 1);
      if rep.is_fn() {
        return type_error("replace with a function is not supported".into());
      }
      let rep = js_str(&rep, ps);
      let mut out = String::new();
      let mut rest = s;
      let mut done = false;
      while !done {
        match rest.find(&pat) {
          Some(i) => {
            out.push_str(&rest[..i]);
            out.push_str(&expand_replacement(&rep, &pat));
            rest = &rest[i + pat.len()..];
            if pat.is_empty() {
              if let Some(c) = rest.chars().next() {
                out.push(c);
                rest = &rest[c.len_utf8()..];
              } else {
                done = true;
                if name == "replaceAll" {
                  break;
                }
              }
            }
            if name == "replace" {
              done = true;
            }
          },
          None => done = true,
        }
      }
      out.push_str(rest);
      Val::Str(out)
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
          let sep = js_str(&sep, ps);
          let parts: Vec<Val> = if sep.is_empty() {
            u.iter().map(|c| Val::Str(from16(&[*c]))).collect()
          } else {
            s.split(sep.as_str())
              .map(|p| Val::Str(p.to_string()))
              .collect()
          };
          Val::Arr(parts.into_iter().take(lim).collect::<Vec<_>>().into())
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

/// `$$` and `$&` in a string replacement.
fn expand_replacement(rep: &str, matched: &str) -> String {
  if !rep.contains('$') {
    return rep.to_string();
  }
  let mut out = String::new();
  let mut chars = rep.chars().peekable();
  while let Some(c) = chars.next() {
    if c == '$' {
      match chars.peek() {
        Some('$') => {
          chars.next();
          out.push('$');
        },
        Some('&') => {
          chars.next();
          out.push_str(matched);
        },
        _ => out.push('$'),
      }
    } else {
      out.push(c);
    }
  }
  out
}

fn array_method(a: &[Val], name: &str, args: &[Val], call: CallFn, ps: ProxyStr) -> Res<Val> {
  let len = a.len();
  let f = arg(args, 0);
  let check_fn = |f: &Val| -> Res<()> {
    if f.is_fn() {
      Ok(())
    } else {
      type_error(format!("{} is not a function", js_str(f, ps)))
    }
  };
  let arr = || Val::Arr(a.to_vec().into());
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
          if matches!(e, Val::Undefined | Val::Null) {
            String::new()
          } else {
            js_str(e, ps)
          }
        })
        .collect();
      let seps = std::iter::repeat_n(sep.as_str(), parts.len().saturating_sub(1));
      check_joined_len(parts.iter().map(String::as_str).chain(seps))?;
      Val::Str(parts.join(&sep))
    },
    "at" => {
      let i = to_integer(num(args, 0));
      let i = if i < 0.0 { len as f64 + i } else { i };
      if i < 0.0 || i >= len as f64 {
        Val::Undefined
      } else {
        a[i as usize].clone()
      }
    },
    "includes" => Val::Bool(
      a[rel_pos(&arg(args, 1), len)..]
        .iter()
        .any(|e| same_value_zero(e, &arg(args, 0))),
    ),
    "indexOf" => Val::Num(
      a.iter()
        .enumerate()
        .skip(rel_pos(&arg(args, 1), len))
        .find(|(_, e)| strict_eq(e, &arg(args, 0)))
        .map(|(i, _)| i as f64)
        .unwrap_or(-1.0),
    ),
    "lastIndexOf" => Val::Num(
      a.iter()
        .enumerate()
        .rev()
        .find(|(_, e)| strict_eq(e, &arg(args, 0)))
        .map(|(i, _)| i as f64)
        .unwrap_or(-1.0),
    ),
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
    "reverse" | "toReversed" => Val::Arr(a.iter().rev().cloned().collect::<Vec<_>>().into()),
    // ES2023 copies, which Babel calls on Node.
    "toSpliced" => {
      let start = rel_index(&arg(args, 0), len, 0.0);
      let skip = match args.len() {
        0 => 0,
        1 => len - start,
        _ => (to_integer(to_number(&args[1])).max(0.0) as usize).min(len - start),
      };
      let mut out = a[..start].to_vec();
      out.extend(args.iter().skip(2).cloned());
      out.extend(a[start + skip..].iter().cloned());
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
      let mut out = a.to_vec();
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
    "pop" => a.last().cloned().unwrap_or(Val::Undefined),
    "shift" => a.first().cloned().unwrap_or(Val::Undefined),
    "fill" => {
      let s = rel_index(&arg(args, 1), len, 0.0);
      let e = rel_index(&arg(args, 2), len, len as f64);
      let mut out = a.to_vec();
      for x in out.iter_mut().take(e).skip(s) {
        *x = arg(args, 0);
      }
      Val::Arr(out.into())
    },
    "sort" | "toSorted" => {
      let mut out = a.to_vec();
      if matches!(f, Val::Undefined) {
        let mut keyed: Vec<(Vec<u16>, Val)> = vec![];
        let mut undef = 0;
        for v in out {
          if matches!(v, Val::Undefined) {
            undef += 1;
          } else {
            keyed.push((utf16(&js_str(&v, ps)), v));
          }
        }
        keyed.sort_by(|x, y| x.0.cmp(&y.0));
        let mut out: Vec<Val> = keyed.into_iter().map(|(_, v)| v).collect();
        out.extend(std::iter::repeat_n(Val::Undefined, undef));
        Val::Arr(out.into())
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
        // Insertion sort keeps it stable and calls the comparator like V8 does for short arrays.
        for i in 1..out.len() {
          let mut j = i;
          while j > 0 {
            let r = to_number(&call(&f, vec![out[j - 1].clone(), out[j].clone()])?);
            if r > 0.0 {
              out.swap(j - 1, j);
              j -= 1;
            } else {
              break;
            }
          }
        }
        Val::Arr(out.into())
      }
    },
    "map" | "forEach" | "filter" | "flatMap" | "some" | "every" | "find" | "findIndex"
    | "findLast" | "findLastIndex" => {
      check_fn(&f)?;
      let order: Vec<usize> = if name.starts_with("findLast") {
        (0..len).rev().collect()
      } else {
        (0..len).collect()
      };
      let mut out = vec![];
      for i in order {
        let r = call(&f, vec![a[i].clone(), idx(i), arr()])?;
        match name {
          "map" => out.push(r),
          "flatMap" => match r {
            Val::Arr(b) => out.extend(std::rc::Rc::unwrap_or_clone(b)),
            r => out.push(r),
          },
          "filter" => {
            if r.truthy() {
              out.push(a[i].clone());
            }
          },
          "some" if r.truthy() => return Ok(Val::Bool(true)),
          "every" if !r.truthy() => return Ok(Val::Bool(false)),
          "find" | "findLast" if r.truthy() => return Ok(a[i].clone()),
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
      let order: Vec<usize> = if name == "reduceRight" {
        (0..len).rev().collect()
      } else {
        (0..len).collect()
      };
      let mut it = order.into_iter();
      let mut acc = if args.len() >= 2 {
        args[1].clone()
      } else {
        match it.next() {
          Some(i) => a[i].clone(),
          None => return type_error("Reduce of empty array with no initial value".into()),
        }
      };
      for i in it {
        acc = call(&f, vec![acc, a[i].clone(), idx(i), arr()])?;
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
  fn missing_builtins_are_named_like_js() {
    let names = builtin_names();
    for n in [
      "String.prototype.isWellFormed",
      "Array.prototype.toSorted",
      "Object.groupBy",
      "Math.f16round",
      "Math.sin",
    ] {
      assert!(names.iter().any(|m| m == n), "{n}");
    }
    let missing = vec![
      "String.prototype.isWellFormed".to_string(),
      "Math.f16round".to_string(),
    ];
    assert!(is_listed(&missing, "String.prototype", "isWellFormed"));
    assert!(is_listed(&missing, "Math", "f16round"));
    assert!(!is_listed(&missing, "String.prototype", "toWellFormed"));
    assert!(!is_listed(&missing, "Array.prototype", "isWellFormed"));
    assert!(!is_listed(&missing, "Math", "f16"));
  }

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
  fn math_round_matches_js() {
    assert_eq!(js_round(2.5), 3.0);
    assert_eq!(js_round(-2.5), -2.0);
    assert!(js_round(-0.4).is_sign_negative());
    assert_eq!(js_round(0.49999999999999994), 0.0);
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
