use indexmap::IndexMap;
use stylex_ast::ast::convertors::{
  convert_key_value_to_str, convert_str_lit_to_string, create_number_expr, create_string_expr,
  get_key_values_from_object, key_value_name,
};
use stylex_ast::ast::factories::{create_key_value_prop, create_object_expression};
use stylex_enums::value_with_default::ValueWithDefault;
use stylex_macros::{stylex_panic, stylex_unreachable};
use stylex_oxc_ast::{
  AstBuilder,
  ast::{Expression as Expr, ObjectExpression as ObjectLit},
};
use stylex_structures::base_css_type::BaseCSSType;
use stylex_structures::nested::{
  KEY_SEPARATOR_ERROR_SUFFIX, NestedConstsValue, NestedNamespace, NestedStringValue, SEPARATOR,
};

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

type LeafTransform = for<'a> fn(&AstBuilder<'a>, &NestedVarsValue) -> Expr<'a>;

fn flatten_nested_vars_impl<'a>(
  b: &AstBuilder<'a>,
  obj: &IndexMap<String, NestedVarsValue>,
  prefix: &str,
  result: &mut IndexMap<String, Expr<'a>>,
  transform_leaf: LeafTransform,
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
        result.insert(full_key, transform_leaf(b, value));
      },
      NestedVarsValue::Namespace(namespace) => {
        flatten_nested_vars_impl(b, namespace, &full_key, result, transform_leaf);
      },
    }
  }
}

fn flatten_nested_consts_impl<'a>(
  b: &AstBuilder<'a>,
  obj: &IndexMap<String, NestedConstsValue>,
  prefix: &str,
  result: &mut IndexMap<String, Expr<'a>>,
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
        result.insert(full_key, flatten_nested_consts_leaf(b, value));
      },
      NestedConstsValue::Namespace(namespace) => {
        flatten_nested_consts_impl(b, namespace, &full_key, result);
      },
    }
  }
}

// The `Namespace` arm is unreachable: callers pass only `is_vars_leaf` values.
fn transform_vars_leaf<'a>(b: &AstBuilder<'a>, value: &NestedVarsValue) -> Expr<'a> {
  match value {
    NestedVarsValue::Str(value) => create_string_expr(b, value),
    NestedVarsValue::CssType(value) => value.clone().to_expr(b),
    NestedVarsValue::Conditional(_) => to_vars_config_value(b, value),
    NestedVarsValue::Namespace(_) => {
      stylex_unreachable!("Nested namespace cannot be transformed as a vars leaf.")
    },
  }
}

fn transform_overrides_leaf<'a>(b: &AstBuilder<'a>, value: &NestedVarsValue) -> Expr<'a> {
  match value {
    NestedVarsValue::Str(value) => create_string_expr(b, value),
    NestedVarsValue::CssType(value) => value_with_default_to_expr(b, &value.value),
    NestedVarsValue::Conditional(_) => to_vars_config_value(b, value),
    NestedVarsValue::Namespace(_) => {
      stylex_unreachable!("Nested namespace cannot be transformed as an overrides leaf.")
    },
  }
}

pub fn to_vars_config_value<'a>(b: &AstBuilder<'a>, value: &NestedVarsValue) -> Expr<'a> {
  match value {
    NestedVarsValue::Str(value) => create_string_expr(b, value),
    NestedVarsValue::CssType(value) => value.clone().to_expr(b),
    NestedVarsValue::Conditional(map) | NestedVarsValue::Namespace(map) => {
      let props = map
        .iter()
        .map(|(key, value)| create_key_value_prop(b, key, to_vars_config_value(b, value)))
        .collect();

      create_object_expression(b, props)
    },
  }
}

pub fn flatten_nested_vars_config<'a>(
  b: &AstBuilder<'a>,
  obj: &IndexMap<String, NestedVarsValue>,
) -> IndexMap<String, Expr<'a>> {
  let mut result = IndexMap::new();
  flatten_nested_vars_impl(b, obj, "", &mut result, transform_vars_leaf);
  result
}

pub fn flatten_nested_overrides_config<'a>(
  b: &AstBuilder<'a>,
  obj: &IndexMap<String, NestedVarsValue>,
) -> IndexMap<String, Expr<'a>> {
  let mut result = IndexMap::new();
  flatten_nested_vars_impl(b, obj, "", &mut result, transform_overrides_leaf);
  result
}

fn flatten_nested_consts_leaf<'a>(b: &AstBuilder<'a>, value: &NestedConstsValue) -> Expr<'a> {
  match value {
    NestedConstsValue::Str(value) => create_string_expr(b, value),
    NestedConstsValue::Num(value) => create_number_expr(b, *value),
    NestedConstsValue::Namespace(_) => {
      stylex_unreachable!("Nested namespace cannot be transformed as a consts leaf.")
    },
  }
}

pub fn flatten_nested_consts_config<'a>(
  b: &AstBuilder<'a>,
  obj: &IndexMap<String, NestedConstsValue>,
) -> IndexMap<String, Expr<'a>> {
  let mut result = IndexMap::new();
  flatten_nested_consts_impl(b, obj, "", &mut result);
  result
}

pub fn object_lit_to_nested_vars_config<'a>(
  b: &AstBuilder<'a>,
  obj: &ObjectLit<'a>,
) -> IndexMap<String, NestedVarsValue> {
  get_key_values_from_object(b, obj)
    .into_iter()
    .filter_map(|key_value| {
      expr_to_nested_vars_value(b, &key_value.value)
        .map(|value| (convert_key_value_to_str(key_value), value))
    })
    .collect()
}

pub fn object_lit_to_nested_string_config<'a>(
  b: &AstBuilder<'a>,
  obj: &ObjectLit<'a>,
) -> IndexMap<String, NestedStringValue> {
  get_key_values_from_object(b, obj)
    .into_iter()
    .filter_map(|key_value| {
      expr_to_nested_string_value(b, &key_value.value)
        .map(|value| (convert_key_value_to_str(key_value), value))
    })
    .collect()
}

pub fn object_lit_to_nested_consts_config<'a>(
  b: &AstBuilder<'a>,
  obj: &ObjectLit<'a>,
) -> IndexMap<String, NestedConstsValue> {
  get_key_values_from_object(b, obj)
    .into_iter()
    .filter_map(|key_value| {
      expr_to_nested_consts_value(b, &key_value.value)
        .map(|value| (convert_key_value_to_str(key_value), value))
    })
    .collect()
}

fn expr_to_nested_vars_value<'a>(b: &AstBuilder<'a>, expr: &Expr<'a>) -> Option<NestedVarsValue> {
  match expr {
    Expr::StringLiteral(strng) => Some(NestedVarsValue::Str(convert_str_lit_to_string(strng))),
    Expr::ObjectExpression(obj) if is_css_type_object(b, obj) => {
      Some(NestedVarsValue::CssType(BaseCSSType::from_object(b, obj)))
    },
    Expr::ObjectExpression(obj) if is_conditional_object(b, obj) => {
      let map = get_key_values_from_object(b, obj)
        .into_iter()
        .map(|key_value| {
          (
            convert_key_value_to_str(key_value),
            to_vars_config_nested_value(b, &key_value.value),
          )
        })
        .collect();

      Some(NestedVarsValue::Conditional(map))
    },
    Expr::ObjectExpression(obj) => {
      let map = object_lit_to_nested_vars_config(b, obj);
      Some(NestedVarsValue::Namespace(map))
    },
    _ => None,
  }
}

fn expr_to_nested_string_value<'a>(
  b: &AstBuilder<'a>,
  expr: &Expr<'a>,
) -> Option<NestedStringValue> {
  match expr {
    Expr::StringLiteral(strng) => Some(NestedStringValue::Str(convert_str_lit_to_string(strng))),
    Expr::ObjectExpression(obj) => Some(NestedStringValue::Namespace(
      object_lit_to_nested_string_config(b, obj),
    )),
    _ => None,
  }
}

fn expr_to_nested_consts_value<'a>(
  b: &AstBuilder<'a>,
  expr: &Expr<'a>,
) -> Option<NestedConstsValue> {
  match expr {
    Expr::StringLiteral(strng) => Some(NestedConstsValue::Str(convert_str_lit_to_string(strng))),
    Expr::NumericLiteral(num) => Some(NestedConstsValue::Num(num.value)),
    Expr::ObjectExpression(obj) => Some(NestedConstsValue::Namespace(
      object_lit_to_nested_consts_config(b, obj),
    )),
    _ => None,
  }
}

fn to_vars_config_nested_value<'a>(b: &AstBuilder<'a>, expr: &Expr<'a>) -> NestedVarsValue {
  match expr {
    Expr::StringLiteral(strng) => NestedVarsValue::Str(convert_str_lit_to_string(strng)),
    Expr::NumericLiteral(num) => NestedVarsValue::Str(num.value.to_string()),
    Expr::BooleanLiteral(boolean) => NestedVarsValue::Str(boolean.value.to_string()),
    Expr::NullLiteral(_) => NestedVarsValue::Str(String::new()),
    Expr::ObjectExpression(obj) => NestedVarsValue::Namespace(
      get_key_values_from_object(b, obj)
        .into_iter()
        .map(|key_value| {
          (
            convert_key_value_to_str(key_value),
            to_vars_config_nested_value(b, &key_value.value),
          )
        })
        .collect(),
    ),
    _ => NestedVarsValue::Str(String::new()),
  }
}

pub fn is_css_type_object<'a>(b: &AstBuilder<'a>, obj: &ObjectLit<'a>) -> bool {
  let mut has_syntax = false;
  let mut has_value = false;

  for key_value in get_key_values_from_object(b, obj) {
    let key = key_value_name(key_value);
    has_syntax |= key == "syntax";
    has_value |= key == "value";
  }

  has_syntax && has_value
}

pub fn is_conditional_object<'a>(b: &AstBuilder<'a>, obj: &ObjectLit<'a>) -> bool {
  let key_values = get_key_values_from_object(b, obj);
  let has_default = key_values
    .iter()
    .any(|key_value| key_value_name(key_value) == "default");

  has_default
    && key_values.iter().all(|key_value| {
      let key = key_value_name(key_value);
      key == "default" || key.starts_with('@')
    })
}

pub fn value_with_default_to_expr<'a>(b: &AstBuilder<'a>, value: &ValueWithDefault) -> Expr<'a> {
  match value {
    ValueWithDefault::Number(value) => create_string_expr(b, &value.to_string()),
    ValueWithDefault::String(value) => create_string_expr(b, value),
    ValueWithDefault::Map(map) => create_object_expression(
      b,
      map
        .iter()
        .map(|(key, value)| create_key_value_prop(b, key, value_with_default_to_expr(b, value)))
        .collect(),
    ),
  }
}

#[cfg(test)]
#[path = "tests/nested_test.rs"]
mod tests;
