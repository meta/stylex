use std::borrow::Cow;

use indexmap::IndexMap;

use stylex_macros::stylex_panic;
use stylex_oxc_ast::{
  AstBuilder,
  ast::{Expression as Expr, ObjectProperty as KeyValueProp},
};
use stylex_structures::pre_rule_value::PreRuleValue;

use crate::shared::utils::core::flat_map_expanded_shorthands::flat_map_expanded_shorthands;
use stylex_ast::ast::convertors::{convert_key_value_to_str, get_key_values_from_object};
use stylex_state::state_manager::StateManager;
use stylex_structures::{order_pair::OrderPair, pair::Pair, raw_value::TRawValue};

use super::css::common::transform_value_cached;

pub(crate) fn obj_entries<'a>(b: &AstBuilder<'a>, obj: &Expr<'a>) -> Vec<&'a KeyValueProp<'a>> {
  let object = match obj {
    Expr::ObjectExpression(o) => o,
    _ => stylex_panic!("Object expected"),
  };

  get_key_values_from_object(b, object)
}

pub(crate) fn obj_from_entries(entries: &[OrderPair]) -> IndexMap<String, TRawValue> {
  let mut map = IndexMap::with_capacity(entries.len());

  for OrderPair(key, value) in entries {
    map.insert(
      key.to_string(),
      match value.as_ref() {
        Some(v) => v.clone(),
        None => stylex_panic!("Value is not a string"),
      },
    );
  }

  map
}

/// Maps each key and converts each raw value to its final CSS text; the last duplicate wins.
/// Keys are dashified first, so the dashed name decides the unit suffix.
pub(crate) fn obj_map_keys_and_transform_values(
  entries: &IndexMap<String, TRawValue>,
  state: &mut StateManager<'_>,
  mapper: impl Fn(&str) -> String,
) -> Vec<Pair> {
  let mut map: IndexMap<String, String> = IndexMap::with_capacity(entries.len());

  for (key, value) in entries {
    let mapped_key = mapper(key);
    let value = transform_value_cached(mapped_key.as_str(), value, state);

    map.insert(mapped_key, value);
  }

  map
    .into_iter()
    .map(|(key, value)| Pair { key, value })
    .collect()
}

/// Transforms values against the camelCase name before dashifying keys, as Babel does for
/// keyframes and view-transition classes.
pub(crate) fn obj_transform_values_then_map_keys(
  entries: &IndexMap<String, TRawValue>,
  state: &mut StateManager<'_>,
  mapper: impl Fn(&str) -> String,
) -> Vec<Pair> {
  let mut map: IndexMap<String, String> = IndexMap::with_capacity(entries.len());
  for (key, value) in entries {
    let transformed = transform_value_cached(key, value, state);
    map.insert(mapper(key), transformed);
  }
  map
    .into_iter()
    .map(|(key, value)| Pair { key, value })
    .collect()
}

pub(crate) fn preprocess_object_properties<'a>(
  style: &Expr<'a>,
  state: &mut StateManager<'a>,
) -> IndexMap<String, TRawValue> {
  let b = &AstBuilder::new(state.allocator());
  let res: Vec<OrderPair> = obj_entries(b, style)
    .iter()
    .flat_map(|pair| {
      let key = convert_key_value_to_str(pair);

      flat_map_expanded_shorthands(
        (Cow::Owned(key), PreRuleValue::Expr(&pair.value)),
        &state.options,
      )
      .into_iter()
      .collect::<Vec<OrderPair>>()
    })
    .filter(|item| item.1.is_some())
    .collect::<Vec<OrderPair>>();

  obj_from_entries(&res)
}

#[cfg(test)]
#[path = "tests/object_tests.rs"]
mod tests;
