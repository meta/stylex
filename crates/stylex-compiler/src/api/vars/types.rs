//! Evaluate stylex.types helpers and compute CSS initial values.

use super::*;

/// Marks a `stylex.types.*` value, an object holding the syntax here and the value in `value`.
pub(crate) const TYPE_KEY: &str = "\u{0}stylex.cssType";

pub(crate) fn typed(syntax: &str, value: Val) -> Val {
  let mut o = Obj::default();
  o.insert(TYPE_KEY.into(), Val::Str(syntax.into()));
  o.insert("value".into(), value);
  Val::Obj(o.into())
}

/// `(syntax, value)` when `v` is a `stylex.types.*` value (Babel's `isCSSType`).
pub(crate) fn as_typed(v: &Val) -> Option<(&str, &Val)> {
  let Val::Obj(o) = v else { return None };
  match (o.get(TYPE_KEY), o.get("value")) {
    (Some(Val::Str(s)), Some(val)) if !matches!(val, Val::Null | Val::Undefined) => {
      Some((s.as_str(), val))
    },
    _ => None,
  }
}

fn convert_numbers(v: &Val, f: &dyn Fn(f64) -> String) -> Val {
  match v {
    Val::Num(n) => Val::Str(f(*n)),
    Val::Obj(o) => Val::Obj(
      o.iter()
        .map(|(k, x)| (k.clone(), convert_numbers(x, f)))
        .collect::<Obj>()
        .into(),
    ),
    v => v.clone(),
  }
}

/// `stylex.types.<name>(value)`.
pub(crate) fn make_type(name: &str, value: &Val) -> Option<Val> {
  let num = |n: f64| stylex_css::utils::number::to_js_string(n);
  let (syntax, v) = match name {
    "angle" => ("<angle>", value.clone()),
    "color" => ("<color>", value.clone()),
    "url" => ("<url>", value.clone()),
    "image" => ("<image>", value.clone()),
    "resolution" => ("<resolution>", value.clone()),
    "time" => ("<time>", value.clone()),
    "transformFunction" => ("<transform-function>", value.clone()),
    "transformList" => ("<transform-list>", value.clone()),
    "integer" => ("<integer>", convert_numbers(value, &num)),
    "number" => ("<number>", convert_numbers(value, &num)),
    "length" | "lengthPercentage" => (
      if name == "length" {
        "<length>"
      } else {
        "<length-percentage>"
      },
      convert_numbers(value, &|n| {
        if n == 0.0 {
          "0".into()
        } else {
          format!("{}px", num(n))
        }
      }),
    ),
    "percentage" => (
      "<percentage>",
      convert_numbers(value, &|n| {
        if n == 0.0 {
          "0".into()
        } else {
          format!("{}%", num(n * 100.0))
        }
      }),
    ),
    _ => return None,
  };
  Some(typed(syntax, v))
}

/// Babel's `getDefaultValue` for a typed var's `initial-value`.
pub(super) fn default_value(v: &Val) -> Res<Option<String>> {
  match v {
    Val::Str(_) | Val::Num(_) => Ok(v.to_js_string()),
    Val::Null | Val::Undefined => Ok(None),
    Val::Arr(_) => bail(ARRAY_VAR),
    Val::Obj(o) => match o.get("default") {
      None | Some(Val::Undefined) => bail("Default value is not defined for variable."),
      Some(d) => default_value(d),
    },
    _ => bail(INVALID_VAR),
  }
}
