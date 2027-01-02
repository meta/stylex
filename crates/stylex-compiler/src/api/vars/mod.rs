//! `defineVars`, `createTheme`, their nested variants and `stylex.types`.

use crate::fx::IndexMap;
use oxc_ast::ast::*;

use crate::api::{first_arg, static_object};
use crate::css::*;
use crate::diagnostics::{self as err, Res, bail};
use crate::eval::{Eval, Scope};
use crate::imports::BindKind;
use crate::options::Opts;
use crate::transform::Cx;
use crate::value::{Obj, Val};
use stylex_css::utils::compare_strings::{compare_strings_with_default_first, sort_strings};
use stylex_css::utils::hash::create_authored_or_hashed_key;
use stylex_css::utils::hash::create_hash;

pub(crate) const SPLIT: &str = "__$$__";

mod create_theme;
mod define_vars;
mod evaluate;
mod nested;
mod types;

pub(crate) use create_theme::dev_theme_class;
pub use create_theme::stylex_create_theme;
pub use define_vars::stylex_define_vars;
pub(crate) use evaluate::eval_typed;
use evaluate::{Pre, pre_eval, resolve_closures};
pub use nested::{
  flatten_nested, stylex_create_theme_nested, stylex_define_vars_nested, unflatten,
};
use types::default_value;
pub(crate) use types::{as_typed, make_type};

pub(crate) fn collect_vars_by_at_rule(
  key: &str,
  name_hash: &str,
  value: &Val,
  coll: &mut IndexMap<String, Vec<String>>,
  at_rules: &[String],
) -> Res<()> {
  match value {
    Val::Str(_) | Val::Num(_) => {
      let v = value.to_js_string().unwrap();
      let k = if at_rules.is_empty() {
        "default".to_string()
      } else {
        let mut s = at_rules.to_vec();
        sort_strings(&mut s);
        s.join(SPLIT)
      };
      coll
        .entry(k)
        .or_default()
        .push(format!("--{name_hash}:{v};"));
    },
    Val::Null | Val::Undefined => {},
    Val::Arr(_) => bail(ARRAY_VAR)?,
    Val::Obj(o) => {
      if !o.contains_key("default") {
        bail(&no_default(key))?;
      }
      for (at, v) in o.iter() {
        let mut next = at_rules.to_vec();
        if at != "default" {
          next.push(at.clone());
        }
        collect_vars_by_at_rule(key, name_hash, v, coll, &next)?;
      }
    },
    _ => bail(INVALID_VAR)?,
  }
  Ok(())
}

pub(crate) fn wrap_with_at_rules(ltr: &str, at_rule: &str) -> String {
  at_rule
    .split(SPLIT)
    .fold(ltr.to_string(), |acc, a| format!("{a}{{{acc}}}"))
}

pub(crate) fn priority_for_at_rule(at_rule: &str) -> f64 {
  if at_rule == "default" {
    1.0
  } else {
    1.0 + at_rule.split(SPLIT).count() as f64
  }
}

const ARRAY_VAR: &str = "Array is not supported in defineVars";
const INVALID_FN: &str = "Function values in defineVars() must be zero-argument and return a static value supported by defineVars().";
const INVALID_VAR: &str = "Invalid value in defineVars";
const NOT_A_THEME: &str = "Can only override variables theme created with defineVars().";

fn no_default(key: &str) -> String {
  format!("Default value is not defined for {key} variable.")
}
