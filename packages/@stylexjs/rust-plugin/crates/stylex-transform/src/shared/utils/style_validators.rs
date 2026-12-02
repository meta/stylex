//! Validation of folded style values: what the reference compiler refuses in
//! a `stylex.create` namespace, a keyframes object, a position-try or
//! view-transition object, or a theme's variable group, framed where it does.

use stylex_constants::constants::{
  api_names::{STYLEX_KEYFRAMES, STYLEX_POSITION_TRY, STYLEX_VIEW_TRANSITION_CLASS},
  common::VAR_GROUP_HASH_KEY,
  messages::{
    DUPLICATE_CONDITIONAL, EXPECTED_CSS_VAR, ILLEGAL_PROP_ARRAY_VALUE, ILLEGAL_PROP_VALUE,
    INVALID_PSEUDO_OR_AT_RULE, NON_OBJECT_KEYFRAME, ONLY_OVERRIDE_DEFINE_VARS,
    ONLY_OVERRIDE_DEFINE_VARS_NESTED, non_static_value, non_style_object,
  },
};
use stylex_css::utils::condition::is_conditional_key;
use stylex_macros::stylex_panic;
use stylex_state::theme_ref::ThemeRef;
use stylex_structures::value_read::{key_name, key_values, literal_text};
use stylex_values::{Element, KeyValue, Node, OpaqueKind, Value};

use crate::shared::{enums::data_structures::theme_vars::ThemeVars, style_host::StyleHost};

/// Whether a value may be a style value: string, number or `null` (dropped later), matching
/// the reference's `val === null || typeof val === 'string' || typeof val === 'number'`.
fn is_style_value_literal(value: &Value) -> bool {
  matches!(
    value,
    Value::String(_) | Value::IllFormedString(_) | Value::Null | Value::Number(_)
  )
}

/// Refuses a non-style-value literal, reported at the literal.
fn reject_unless_style_value_literal(node: &Node, host: &mut dyn StyleHost) {
  if !is_style_value_literal(&node.value) {
    host.fail_at(node, ILLEGAL_PROP_VALUE);
  }
}

/// Refuses a fallback array with a non-style-value entry, reported at the array. Upstream
/// picks the message by position (`basic-validation.js:31` and `:86`).
fn reject_unless_style_value_array(
  array: &Node,
  items: &[Option<Element>],
  message: &str,
  host: &mut dyn StyleHost,
) {
  for element in items.iter().flatten() {
    if !is_style_value_literal(&element.node.value) {
      host.fail_at(array, message);
    }
  }
}

pub(crate) fn validate_namespace(
  namespaces: &[&KeyValue],
  conditions: &[String],
  host: &mut dyn StyleHost,
) {
  for namespace in namespaces {
    match &namespace.value.value {
      value if value.is_literal() => reject_unless_style_value_literal(&namespace.value, host),
      Value::Array(items) => {
        reject_unless_style_value_array(&namespace.value, items, ILLEGAL_PROP_ARRAY_VALUE, host);
      },
      Value::Object(object) => {
        let key = key_name(&namespace.key).into_owned();

        if is_conditional_key(&key) {
          if conditions.contains(&key) {
            host.fail_at(&namespace.value, DUPLICATE_CONDITIONAL);
          }

          let nested_key_values = key_values(object);

          let mut extended_conditions = conditions.to_vec();
          extended_conditions.push(key);

          validate_namespace(&nested_key_values, &extended_conditions, host);
        } else {
          let conditional_styles_key_values = key_values(object);

          for conditional_style in conditional_styles_key_values {
            validate_conditional_styles(conditional_style, &[], host);
          }
        }
      },
      _ => {},
    }
  }
}

pub(crate) fn validate_conditional_styles(
  inner_key_value: &KeyValue,
  conditions: &[String],
  host: &mut dyn StyleHost,
) {
  let inner_key = key_name(&inner_key_value.key).into_owned();
  let inner_value = &inner_key_value.value;

  if !(is_conditional_key(&inner_key)
      // This is a placeholder for `defineConsts` values that are later inlined
      || inner_key.starts_with("var(--")
      || inner_key == "default")
  {
    stylex_panic!("{}", INVALID_PSEUDO_OR_AT_RULE);
  }

  if conditions.contains(&inner_key) {
    stylex_panic!("{}", DUPLICATE_CONDITIONAL);
  }

  // Conditional values are held to the same literal set.
  match &inner_value.value {
    value if value.is_literal() => reject_unless_style_value_literal(inner_value, host),
    Value::Array(items) => {
      reject_unless_style_value_array(inner_value, items, ILLEGAL_PROP_VALUE, host);
    },
    Value::Object(object) => {
      let nested_key_values = key_values(object);

      let mut extended_conditions = conditions.to_vec();
      extended_conditions.push(inner_key);

      for nested_key_value in nested_key_values {
        validate_conditional_styles(nested_key_value, &extended_conditions, host);
      }
    },
    // An identifier (or a plain `undefined`) is left to flattening.
    Value::Undefined => {},
    Value::Opaque(opaque) if matches!(opaque.kind, OpaqueKind::Ident(_)) => {},
    _ => host.fail_at(inner_value, ILLEGAL_PROP_VALUE),
  }
}

/// Refuses a keyframes argument that is not an object of objects; `None` is an
/// argument that did not fold.
pub(crate) fn assert_valid_keyframes(obj: Option<&Node>, host: &mut dyn StyleHost) {
  match obj {
    Some(node) => match &node.value {
      Value::Object(object) => {
        for key_value in key_values(object) {
          if !key_value.value.value.is_object() {
            host.fail_at(node, NON_OBJECT_KEYFRAME);
          }
        }
      },
      _ => host.fail_at(node, &non_style_object(STYLEX_KEYFRAMES)),
    },
    None => stylex_panic!("{}", non_static_value(STYLEX_KEYFRAMES)),
  }
}

/// Refuses an object with a key outside `valid_keys`, reported at the object.
pub(crate) fn assert_valid_properties(
  obj: Option<&Node>,
  valid_keys: &[&str],
  error_message: &str,
  host: &mut dyn StyleHost,
) {
  if let Some(node) = obj
    && let Value::Object(object) = &node.value
  {
    for key_value in key_values(object) {
      let key = key_name(&key_value.key);
      if !valid_keys.contains(&key.as_ref()) {
        host.fail_at(node, error_message);
      }
    }
  }
}

fn assert_stylex_arg(value: Option<&Node>, host: &mut dyn StyleHost, fn_name: &str) {
  match value {
    Some(node) => {
      if !node.value.is_object() {
        host.fail_at(node, &non_style_object(fn_name));
      }
    },
    None => stylex_panic!("{}", non_static_value(fn_name)),
  }
}

pub(crate) fn assert_valid_position_try(obj: Option<&Node>, host: &mut dyn StyleHost) {
  assert_stylex_arg(obj, host, STYLEX_POSITION_TRY);
}

pub(crate) fn assert_valid_view_transition_class(obj: Option<&Node>, host: &mut dyn StyleHost) {
  assert_stylex_arg(obj, host, STYLEX_VIEW_TRANSITION_CLASS);
}

/// The first argument of `createTheme`: a variable group, or a folded value
/// (`None` when it did not fold to data).
pub(crate) enum ThemeVarsInput {
  Group(ThemeRef),
  Value(Option<Node>),
}

/// The variable group a theme overrides and where its variable names come from; refuses
/// anything else.
pub(crate) fn validate_theme_variables(variables: ThemeVarsInput) -> (String, ThemeVars) {
  let node = match variables {
    ThemeVarsInput::Group(mut theme_ref) => {
      let value = theme_ref.get(VAR_GROUP_HASH_KEY);
      let group_name = or_refuse_nameless_group(value.as_css_var()).to_owned();

      return (group_name, ThemeVars::Group(theme_ref));
    },
    ThemeVarsInput::Value(node) => node,
  };

  let Some(Value::Object(object)) = node.map(|node| node.value) else {
    stylex_panic!("{}", ONLY_OVERRIDE_DEFINE_VARS)
  };

  let key_values = key_values(&object);

  let group_name = key_values
    .iter()
    .filter(|key_value| key_name(&key_value.key) == VAR_GROUP_HASH_KEY)
    .find_map(|key_value| {
      let value = &key_value.value.value;
      value
        .is_literal()
        .then(|| literal_text(value))
        .flatten()
        .filter(|value| !value.is_empty())
    });

  match group_name {
    Some(group_name) => (
      group_name,
      ThemeVars::Object(key_values.into_iter().cloned().collect()),
    ),
    None => stylex_panic!("{}", ONLY_OVERRIDE_DEFINE_VARS),
  }
}

/// Refuses a `createThemeNested` first argument that is neither a variable group nor an
/// object naming one.
pub(crate) fn validate_nested_theme_variables(variables: &ThemeVarsInput) {
  match variables {
    ThemeVarsInput::Group(theme_ref) => {
      let mut theme_ref = theme_ref.clone();
      let value = theme_ref.get(VAR_GROUP_HASH_KEY);

      // Only the refusal is needed; sharing the reader keeps the message identical to
      // `createTheme`.
      or_refuse_nameless_group(value.as_css_var());
    },
    ThemeVarsInput::Value(node) => {
      let Some(key_values) = node
        .as_ref()
        .and_then(|node| node.value.as_object())
        .map(key_values)
      else {
        stylex_panic!("{}", ONLY_OVERRIDE_DEFINE_VARS_NESTED)
      };

      let has_var_group_hash = key_values.into_iter().any(|key_value| {
        let value = &key_value.value.value;
        key_name(&key_value.key) == VAR_GROUP_HASH_KEY
          && value
            .is_literal()
            .then(|| literal_text(value))
            .flatten()
            .filter(|value| !value.is_empty())
            .is_some()
      });

      if !has_var_group_hash {
        stylex_panic!("{}", ONLY_OVERRIDE_DEFINE_VARS_NESTED);
      }
    },
  }
}

/// `value`, or the refusal for a group hash naming no variable (unreachable; excluded from
/// coverage).
#[cfg_attr(coverage_nightly, coverage(off))]
pub(crate) fn or_refuse_nameless_group(value: Option<&str>) -> &str {
  match value {
    Some(value) => value,
    None => stylex_panic!("{}", EXPECTED_CSS_VAR),
  }
}
