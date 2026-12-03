use std::borrow::Cow;

use crate::shared::style_host::StyleState;
use stylex_utils::collections::FxIndexMap as IndexMap;

use stylex_macros::stylex_panic;
use stylex_structures::pre_rule_value::PreRuleValue;
use stylex_structures::value_read::{key_name, key_values};
use stylex_values::{KeyValue, Node};

use crate::shared::utils::core::flat_map_expanded_shorthands::flat_map_expanded_shorthands;
use stylex_structures::{order_pair::OrderPair, pair::Pair, raw_value::TRawValue};

use super::css::common::transform_value_cached;

pub(crate) fn obj_entries(obj: &Node) -> Vec<&KeyValue> {
  let object = match obj.value.as_object() {
    Some(o) => o,
    None => stylex_panic!("Object expected"),
  };

  key_values(object)
}

pub(crate) fn obj_from_entries(entries: &[OrderPair]) -> IndexMap<String, TRawValue> {
  let mut map = IndexMap::with_capacity_and_hasher(entries.len(), Default::default());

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
  state: &mut dyn StyleState,
  mapper: impl Fn(&str) -> String,
) -> Vec<Pair> {
  let mut map: IndexMap<String, String> =
    IndexMap::with_capacity_and_hasher(entries.len(), Default::default());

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
  state: &mut dyn StyleState,
  mapper: impl Fn(&str) -> String,
) -> Vec<Pair> {
  let mut map: IndexMap<String, String> =
    IndexMap::with_capacity_and_hasher(entries.len(), Default::default());
  for (key, value) in entries {
    let transformed = transform_value_cached(key, value, state);
    map.insert(mapper(key), transformed);
  }
  map
    .into_iter()
    .map(|(key, value)| Pair { key, value })
    .collect()
}

pub(crate) fn preprocess_object_properties(
  style: &Node,
  state: &mut dyn StyleState,
) -> IndexMap<String, TRawValue> {
  let res: Vec<OrderPair> = obj_entries(style)
    .into_iter()
    .flat_map(|pair| {
      let key = key_name(&pair.key).into_owned();

      flat_map_expanded_shorthands(
        (
          Cow::Owned(key),
          PreRuleValue::Value(pair.value.value.clone()),
        ),
        state.options(),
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
