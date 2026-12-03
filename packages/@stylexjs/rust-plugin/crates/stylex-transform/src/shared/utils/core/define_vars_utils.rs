use std::rc::Rc;

use stylex_constants::constants::{
  common::SPLIT_TOKEN,
  messages::{EXPECTED_CSS_VAR, missing_default_value},
};
use stylex_css::utils::compare_strings::compare_strings;
use stylex_enums::value_with_default::ValueWithDefault;
use stylex_macros::stylex_panic;
use stylex_state::types::{ClassPathsInNamespace, InjectableStylesMap};
use stylex_structures::{
  base_css_type::BaseCSSType,
  value_read::{key_name, key_values, literal_text},
};
use stylex_types::{
  enums::data_structures::injectable_style::InjectableStyleKind,
  structures::injectable_style::InjectableStyle,
};
use stylex_utils::collections::FxIndexMap as IndexMap;
use stylex_utils::hash::create_hash;
use stylex_values::{Node, Object, Value};

/// One variable of a group: its hashed name, its value and its `@property` type.
pub(crate) struct DefinedVar<'n> {
  pub(crate) hash_name: String,
  pub(crate) value: &'n Node,
  pub(crate) css_type: Option<BaseCSSType>,
}

pub(crate) fn construct_css_variables_string(
  variables: &IndexMap<String, DefinedVar<'_>>,
  theme_name_hash: &String,
  typed_variables: &mut InjectableStylesMap,
) -> InjectableStylesMap {
  let mut rules_by_at_rule = IndexMap::default();

  for (key, var) in variables.iter() {
    collect_vars_by_at_rules(key, var, &mut rules_by_at_rule, &[], typed_variables);
  }

  let mut result: InjectableStylesMap = IndexMap::default();

  for (at_rule, value) in rules_by_at_rule.iter() {
    let suffix = if at_rule == "default" {
      String::default()
    } else {
      format!("-{}", create_hash(at_rule))
    };

    let selector = format!(":root, .{theme_name_hash}");

    let mut ltr = format!("{selector}{{{}}}", value.join(""));

    if at_rule != "default" {
      ltr = wrap_with_at_rules(ltr.as_str(), at_rule);
    }

    result.insert(
      format!("{}{}", theme_name_hash, suffix).into(),
      InjectableStyle::regular(ltr, Some(var_group_priority(at_rule))),
    );
  }

  result
}

pub(crate) fn collect_vars_by_at_rules(
  key: &String,
  var: &DefinedVar<'_>,
  collection: &mut ClassPathsInNamespace,
  at_rules: &[String],
  typed_variables: &mut InjectableStylesMap,
) {
  let DefinedVar {
    hash_name,
    value,
    css_type,
  } = var;

  if let Some(css_type) = css_type {
    let values = match css_type.value.as_map() {
      Some(v) => v,
      None => stylex_panic!("Value must be a map"),
    };

    let initial_value = get_nitial_value_of_css_type(values);

    let property = format!(
      "@property --{} {{ syntax: \"{}\"; inherits: true; initial-value: {} }}",
      hash_name, css_type.syntax, initial_value
    );

    typed_variables.insert(
      hash_name.clone().into(),
      Rc::new(InjectableStyleKind::Regular(InjectableStyle {
        ltr: property,
        ..Default::default()
      })),
    );
  }

  match &value.value {
    Value::Array(_) => stylex_panic!(
      // Babel's wording (stylex-vars-utils.js).
      "Array is not supported in defineVars"
    ),
    literal if literal.is_literal() => {
      if let Value::Null = literal {
        return;
      }

      let val = match literal_text(literal) {
        Some(v) => v,
        None => stylex_panic!("{}", EXPECTED_CSS_VAR),
      };

      let key = if at_rules.is_empty() {
        "default".to_string()
      } else {
        let mut keys = at_rules.to_vec();
        // Upstream's bare `.sort()`: UTF-16 code units, not UTF-8 bytes.
        keys.sort_unstable_by(|a, b| compare_strings(a, b));
        keys.join(SPLIT_TOKEN)
      };

      collection
        .entry(key)
        .or_default()
        .push(["--", hash_name.as_str(), ":", val.as_ref(), ";"].concat());
    },
    Value::Object(obj) => {
      if object_needs_a_default(obj) {
        stylex_panic!("{}", missing_default_value(key));
      }

      for key_value in key_values(obj) {
        let at_rule = key_name(&key_value.key).into_owned();

        let extended_at_rules = if at_rule == "default" {
          at_rules.to_vec()
        } else {
          let mut new_at_rule = at_rules.to_vec();
          new_at_rule.push(at_rule.clone());
          new_at_rule
        };

        // Pass the variable's own name down (not the at-rule), as the reference does.
        collect_vars_by_at_rules(
          key,
          &DefinedVar {
            hash_name: hash_name.clone(),
            value: &key_value.value,
            css_type: None,
          },
          collection,
          &extended_at_rules,
          typed_variables,
        );
      }
    },
    _ => {},
  }
}

/// Whether `value` or any nested object lacks a required `default`, as
/// `normalizeDefineVarsValue` checks recursively. CSS types (`syntax` + `value`) are not
/// at-rule maps and are not descended into.
pub(crate) fn any_level_needs_a_default(value: &Node) -> bool {
  let Some(obj) = value.value.as_object() else {
    return false;
  };

  if object_needs_a_default(obj) {
    return true;
  }

  if is_css_type_object(obj) {
    return false;
  }

  key_values(obj)
    .into_iter()
    .any(|key_value| any_level_needs_a_default(&key_value.value))
}

/// Which of `default`, `syntax` and `value` `obj` carries.
struct DefaultBearingKeys {
  syntax: bool,
  value: bool,
  default: bool,
}

impl DefaultBearingKeys {
  fn of(obj: &Object) -> Self {
    let mut found = Self {
      syntax: false,
      value: false,
      default: false,
    };

    for key_value in key_values(obj) {
      match key_name(&key_value.key).as_ref() {
        "syntax" => found.syntax = true,
        "value" => found.value = true,
        "default" => found.default = true,
        _ => {},
      }
    }

    found
  }

  /// A CSS type is the `syntax` and `value` pair.
  fn is_css_type(&self) -> bool {
    self.syntax && self.value
  }
}

/// Whether `obj` is a CSS type — the `syntax` and `value` pair.
fn is_css_type_object(obj: &Object) -> bool {
  DefaultBearingKeys::of(obj).is_css_type()
}

pub(crate) fn object_needs_a_default(obj: &Object) -> bool {
  let found = DefaultBearingKeys::of(obj);

  !(found.default || found.is_css_type())
}

fn get_nitial_value_of_css_type(values: &IndexMap<String, ValueWithDefault>) -> String {
  values
    .get("default")
    .map(|value| match value {
      ValueWithDefault::Number(num) => num.to_string(),
      ValueWithDefault::String(strng) => strng.clone(),
      ValueWithDefault::Map(map) => get_nitial_value_of_css_type(map),
    })
    .unwrap_or_else(|| stylex_panic!("CSS type requires a default value but none was provided."))
}

pub(crate) fn wrap_with_at_rules(ltr: &str, at_rule: &str) -> String {
  at_rule
    .split(SPLIT_TOKEN)
    .fold(ltr.to_string(), |acc, at_rule| {
      format!("{}{{{}}}", at_rule, acc)
    })
}

fn priority_for_at_rule(at_rule: &str) -> f64 {
  if at_rule == "default" {
    1.0
  } else {
    1.0 + at_rule.split(SPLIT_TOKEN).count() as f64
  }
}

/// Priority of a var group's rule at `at_rule`.
/// Never round this or [`theme_override_priority`]: ties fall through to a content sort.
pub(crate) fn var_group_priority(at_rule: &str) -> f64 {
  priority_for_at_rule(at_rule) / 10.0
}

/// Priority of a theme override's rule at `at_rule`.
///
/// Never rounded; see [`var_group_priority`].
pub(crate) fn theme_override_priority(at_rule: &str) -> f64 {
  0.4 + priority_for_at_rule(at_rule) / 10.0
}

#[cfg(test)]
#[path = "tests/define_vars_utils_tests.rs"]
mod tests;
