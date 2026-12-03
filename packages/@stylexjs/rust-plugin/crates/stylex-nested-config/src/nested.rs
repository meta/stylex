type IndexMap<K, V> = indexmap::IndexMap<K, V, rustc_hash::FxBuildHasher>;
use stylex_enums::value_with_default::ValueWithDefault;
use stylex_macros::{stylex_panic, stylex_unreachable};
use stylex_structures::base_css_type::BaseCSSType;
use stylex_structures::nested::{
  KEY_SEPARATOR_ERROR_SUFFIX, NestedConstsValue, NestedNamespace, NestedStringValue, SEPARATOR,
};
use stylex_structures::value_read::{key_name, key_values, string_text};
use stylex_values::{Node, Object, Value};

/// A string leaf.
fn string_node(value: &str) -> Node {
  Node::string(value)
}

/// An object of string-keyed values, as the compiler writes one.
fn object_node(pairs: impl IntoIterator<Item = (String, Node)>) -> Node {
  Node::made(Value::Object(Object::from_pairs(pairs)))
}

/// A string literal's text (refusing a lone surrogate); `None` for any other value.
fn string_literal(value: &Value) -> Option<String> {
  match value {
    Value::String(_) | Value::IllFormedString(_) => string_text(value).map(str::to_owned),
    _ => None,
  }
}

#[derive(Debug, Clone, PartialEq)]
pub enum NestedVarsValue {
  Str(String),
  CssType(BaseCSSType),
  Conditional(IndexMap<String, NestedVarsValue>),
  Namespace(IndexMap<String, NestedVarsValue>),
}

impl NestedNamespace for NestedVarsValue {
  fn as_namespace(&self) -> Option<&IndexMap<String, Self>> {
    match self {
      Self::Namespace(map) => Some(map),
      Self::Str(_) | Self::CssType(_) | Self::Conditional(_) => None,
    }
  }
}

pub fn is_vars_leaf(value: &NestedVarsValue) -> bool {
  match value {
    NestedVarsValue::Str(_) | NestedVarsValue::CssType(_) | NestedVarsValue::Conditional(_) => true,
    NestedVarsValue::Namespace(_) => false,
  }
}

fn flatten_nested_vars_impl(
  obj: &IndexMap<String, NestedVarsValue>,
  prefix: &str,
  result: &mut IndexMap<String, Node>,
  transform_leaf: fn(&NestedVarsValue) -> Node,
) {
  for (key, value) in obj {
    if key.contains(SEPARATOR) {
      stylex_panic!("Key \"{key}\" {}", KEY_SEPARATOR_ERROR_SUFFIX);
    }

    let full_key = if prefix.is_empty() {
      key.clone()
    } else {
      format!("{prefix}{SEPARATOR}{key}")
    };

    match value {
      NestedVarsValue::Str(_) | NestedVarsValue::CssType(_) | NestedVarsValue::Conditional(_) => {
        result.insert(full_key, transform_leaf(value));
      },
      NestedVarsValue::Namespace(namespace) => {
        flatten_nested_vars_impl(namespace, &full_key, result, transform_leaf);
      },
    }
  }
}

fn flatten_nested_consts_impl(
  obj: &IndexMap<String, NestedConstsValue>,
  prefix: &str,
  result: &mut IndexMap<String, Node>,
) {
  for (key, value) in obj {
    if key.contains(SEPARATOR) {
      stylex_panic!("Key \"{key}\" {}", KEY_SEPARATOR_ERROR_SUFFIX);
    }

    let full_key = if prefix.is_empty() {
      key.clone()
    } else {
      format!("{prefix}{SEPARATOR}{key}")
    };

    match value {
      NestedConstsValue::Str(_) | NestedConstsValue::Num(_) => {
        result.insert(full_key, flatten_nested_consts_leaf(value));
      },
      NestedConstsValue::Namespace(namespace) => {
        flatten_nested_consts_impl(namespace, &full_key, result);
      },
    }
  }
}

// The `Namespace` arm is unreachable: callers pass only `is_vars_leaf` values.
fn transform_vars_leaf(value: &NestedVarsValue) -> Node {
  match value {
    NestedVarsValue::Str(value) => string_node(value),
    NestedVarsValue::CssType(value) => value.to_node(),
    NestedVarsValue::Conditional(_) => to_vars_config_value(value),
    NestedVarsValue::Namespace(_) => {
      stylex_unreachable!("Nested namespace cannot be transformed as a vars leaf.")
    },
  }
}

fn transform_overrides_leaf(value: &NestedVarsValue) -> Node {
  match value {
    NestedVarsValue::Str(value) => string_node(value),
    NestedVarsValue::CssType(value) => value_with_default_to_node(&value.value),
    NestedVarsValue::Conditional(_) => to_vars_config_value(value),
    NestedVarsValue::Namespace(_) => {
      stylex_unreachable!("Nested namespace cannot be transformed as an overrides leaf.")
    },
  }
}

pub fn to_vars_config_value(value: &NestedVarsValue) -> Node {
  match value {
    NestedVarsValue::Str(value) => string_node(value),
    NestedVarsValue::CssType(value) => value.to_node(),
    NestedVarsValue::Conditional(map) | NestedVarsValue::Namespace(map) => object_node(
      map
        .iter()
        .map(|(key, value)| (key.clone(), to_vars_config_value(value))),
    ),
  }
}

pub fn flatten_nested_vars_config(
  obj: &IndexMap<String, NestedVarsValue>,
) -> IndexMap<String, Node> {
  let mut result = IndexMap::default();
  flatten_nested_vars_impl(obj, "", &mut result, transform_vars_leaf);
  result
}

pub fn flatten_nested_overrides_config(
  obj: &IndexMap<String, NestedVarsValue>,
) -> IndexMap<String, Node> {
  let mut result = IndexMap::default();
  flatten_nested_vars_impl(obj, "", &mut result, transform_overrides_leaf);
  result
}

fn flatten_nested_consts_leaf(value: &NestedConstsValue) -> Node {
  match value {
    NestedConstsValue::Str(value) => string_node(value),
    NestedConstsValue::Num(value) => Node::number(*value),
    NestedConstsValue::Namespace(_) => {
      stylex_unreachable!("Nested namespace cannot be transformed as a consts leaf.")
    },
  }
}

pub fn flatten_nested_consts_config(
  obj: &IndexMap<String, NestedConstsValue>,
) -> IndexMap<String, Node> {
  let mut result = IndexMap::default();
  flatten_nested_consts_impl(obj, "", &mut result);
  result
}

pub fn object_to_nested_vars_config(obj: &Object) -> IndexMap<String, NestedVarsValue> {
  key_values(obj)
    .into_iter()
    .filter_map(|key_value| {
      node_to_nested_vars_value(&key_value.value)
        .map(|value| (key_name(&key_value.key).into_owned(), value))
    })
    .collect()
}

pub fn object_to_nested_string_config(obj: &Object) -> IndexMap<String, NestedStringValue> {
  key_values(obj)
    .into_iter()
    .filter_map(|key_value| {
      node_to_nested_string_value(&key_value.value)
        .map(|value| (key_name(&key_value.key).into_owned(), value))
    })
    .collect()
}

pub fn object_to_nested_consts_config(obj: &Object) -> IndexMap<String, NestedConstsValue> {
  key_values(obj)
    .into_iter()
    .filter_map(|key_value| {
      node_to_nested_consts_value(&key_value.value)
        .map(|value| (key_name(&key_value.key).into_owned(), value))
    })
    .collect()
}

fn node_to_nested_vars_value(node: &Node) -> Option<NestedVarsValue> {
  match &node.value {
    value @ (Value::String(_) | Value::IllFormedString(_)) => {
      string_literal(value).map(NestedVarsValue::Str)
    },
    Value::Object(obj) if is_css_type_object(obj) => {
      Some(NestedVarsValue::CssType(BaseCSSType::from_object(obj)))
    },
    Value::Object(obj) if is_conditional_object(obj) => {
      let map = key_values(obj)
        .into_iter()
        .map(|key_value| {
          (
            key_name(&key_value.key).into_owned(),
            to_vars_config_nested_value(&key_value.value),
          )
        })
        .collect();

      Some(NestedVarsValue::Conditional(map))
    },
    Value::Object(obj) => {
      let map = object_to_nested_vars_config(obj);
      Some(NestedVarsValue::Namespace(map))
    },
    _ => None,
  }
}

fn node_to_nested_string_value(node: &Node) -> Option<NestedStringValue> {
  match &node.value {
    value @ (Value::String(_) | Value::IllFormedString(_)) => {
      string_literal(value).map(NestedStringValue::Str)
    },
    Value::Object(obj) => Some(NestedStringValue::Namespace(
      object_to_nested_string_config(obj),
    )),
    _ => None,
  }
}

fn node_to_nested_consts_value(node: &Node) -> Option<NestedConstsValue> {
  match &node.value {
    value @ (Value::String(_) | Value::IllFormedString(_)) => {
      string_literal(value).map(NestedConstsValue::Str)
    },
    Value::Number(value) => Some(NestedConstsValue::Num(*value)),
    Value::Object(obj) => Some(NestedConstsValue::Namespace(
      object_to_nested_consts_config(obj),
    )),
    _ => None,
  }
}

fn to_vars_config_nested_value(node: &Node) -> NestedVarsValue {
  match &node.value {
    value @ (Value::String(_) | Value::IllFormedString(_)) => {
      NestedVarsValue::Str(string_literal(value).unwrap_or_default())
    },
    Value::Number(value) => NestedVarsValue::Str(value.to_string()),
    Value::Bool(value) => NestedVarsValue::Str(value.to_string()),
    Value::Null => NestedVarsValue::Str(String::new()),
    Value::Object(obj) => NestedVarsValue::Namespace(
      key_values(obj)
        .into_iter()
        .map(|key_value| {
          (
            key_name(&key_value.key).into_owned(),
            to_vars_config_nested_value(&key_value.value),
          )
        })
        .collect(),
    ),
    _ => NestedVarsValue::Str(String::new()),
  }
}

pub fn is_css_type_object(obj: &Object) -> bool {
  let mut has_syntax = false;
  let mut has_value = false;

  for key_value in key_values(obj) {
    let key = key_name(&key_value.key);
    has_syntax |= key == "syntax";
    has_value |= key == "value";
  }

  has_syntax && has_value
}

pub fn is_conditional_object(obj: &Object) -> bool {
  let key_values = key_values(obj);
  let has_default = key_values
    .iter()
    .any(|key_value| key_name(&key_value.key) == "default");

  has_default
    && key_values.iter().all(|key_value| {
      let key = key_name(&key_value.key);
      key == "default" || key.starts_with('@')
    })
}

pub fn value_with_default_to_node(value: &ValueWithDefault) -> Node {
  match value {
    ValueWithDefault::Number(value) => string_node(&value.to_string()),
    ValueWithDefault::String(value) => string_node(value),
    ValueWithDefault::Map(map) => object_node(
      map
        .iter()
        .map(|(key, value)| (key.clone(), value_with_default_to_node(value))),
    ),
  }
}

#[cfg(test)]
#[path = "tests/nested_test.rs"]
mod tests;
