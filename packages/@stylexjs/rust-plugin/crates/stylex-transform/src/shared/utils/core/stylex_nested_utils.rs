use std::rc::Rc;

use stylex_constants::constants::common::{COMPILED_KEY, VAR_GROUP_HASH_KEY};
use stylex_macros::stylex_unreachable;
use stylex_structures::nested::SEPARATOR;
use stylex_utils::collections::FxIndexMap as IndexMap;

use stylex_state::{
  flat_compiled_styles_value::FlatCompiledStylesValue, types::FlatCompiledStyles,
};
use stylex_values::{Node, Object, Value};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum UnflattenedCompiledStylesValue {
  Leaf(Rc<FlatCompiledStylesValue>),
  Object(IndexMap<String, UnflattenedCompiledStylesValue>),
}

pub(crate) fn unflatten_object(
  flat_obj: &FlatCompiledStyles,
) -> IndexMap<String, UnflattenedCompiledStylesValue> {
  let mut result = IndexMap::default();

  for (key, value) in flat_obj {
    if is_special_key(key) || !key.contains(SEPARATOR) {
      result.insert(
        key.clone(),
        UnflattenedCompiledStylesValue::Leaf(value.clone()),
      );
      continue;
    }

    let parts = key.split(SEPARATOR).collect::<Vec<_>>();
    let leaf_key = parts[parts.len() - 1];
    let mut current = &mut result;

    for part in &parts[..parts.len() - 1] {
      let entry = current
        .entry((*part).to_string())
        .or_insert_with(|| UnflattenedCompiledStylesValue::Object(IndexMap::default()));

      // An existing leaf gives way to an object for the deeper parts.
      if !matches!(entry, UnflattenedCompiledStylesValue::Object(_)) {
        *entry = UnflattenedCompiledStylesValue::Object(IndexMap::default());
      }

      current = object_under(entry);
    }

    current.insert(
      leaf_key.to_string(),
      UnflattenedCompiledStylesValue::Leaf(value.clone()),
    );
  }

  result
}

/// The object a flattened map of values is written as.
pub(crate) fn node_map_to_object(map: IndexMap<String, Node>) -> Node {
  Node::made(Value::Object(Object::from_pairs(map)))
}

/// The object a flattened map of strings is written as.
pub(crate) fn string_map_to_object(map: IndexMap<String, String>) -> Node {
  node_map_to_object(
    map
      .into_iter()
      .map(|(key, value)| (key, Node::string(value)))
      .collect(),
  )
}

/// The object `value` holds; the caller guarantees it is an object.
#[cfg_attr(coverage_nightly, coverage(off))]
fn object_under(
  value: &mut UnflattenedCompiledStylesValue,
) -> &mut IndexMap<String, UnflattenedCompiledStylesValue> {
  match value {
    UnflattenedCompiledStylesValue::Object(map) => map,
    UnflattenedCompiledStylesValue::Leaf(_) => {
      stylex_unreachable!("Expected unflattened intermediate object.")
    },
  }
}

fn is_special_key(key: &str) -> bool {
  key == VAR_GROUP_HASH_KEY || key == COMPILED_KEY
}
