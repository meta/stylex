use std::rc::Rc;

use stylex_utils::collections::FxIndexMap as IndexMap;
use stylex_ast::ast::convertors::convert_lit_to_number;
use stylex_ast::ast::views::as_key_value;
use stylex_nested_config::nested::{NestedVarsValue, flatten_nested_vars_config};
use stylex_oxc_ast::ast::Expression as Expr;
use stylex_structures::nested::{NestedStringValue, flatten_nested_string_config};

use crate::shared::utils::core::{
  js_to_ast::convert_unflattened_object_to_ast,
  stylex_nested_utils::{UnflattenedCompiledStylesValue, unflatten_object},
};
use crate::tests::support::builder;
use stylex_state::{
  flat_compiled_styles_value::FlatCompiledStylesValue, types::FlatCompiledStyles,
};

fn namespace(entries: Vec<(&str, NestedVarsValue)>) -> NestedVarsValue {
  NestedVarsValue::Namespace(
    entries
      .into_iter()
      .map(|(key, value)| (key.to_string(), value))
      .collect(),
  )
}

fn flat_styles(entries: Vec<(&str, FlatCompiledStylesValue)>) -> FlatCompiledStyles {
  entries
    .into_iter()
    .map(|(key, value)| (key.to_string(), Rc::new(value)))
    .collect()
}

fn lit_string(node: &stylex_values::Node) -> String {
  match node.value.as_str() {
    Some(value) => value.to_owned(),
    None => panic!("expected string literal"),
  }
}

fn lit_number(expr: &Expr) -> f64 {
  if !expr.is_literal() {
    panic!("expected number literal")
  }

  match convert_lit_to_number(expr) {
    Ok(value) => value,
    Err(_) => panic!("expected number literal"),
  }
}

fn object_prop<'e, 'a>(expr: &'e Expr<'a>, name: &str) -> &'e Expr<'a> {
  let Expr::ObjectExpression(obj) = expr else {
    panic!("expected object expression")
  };

  for key_value in obj
    .properties
    .iter()
    .map(|prop| as_key_value(prop).unwrap_or_else(|| panic!("expected a key-value property")))
  {
    if stylex_ast::ast::convertors::convert_key_value_to_str(key_value) == name {
      return &key_value.value;
    }
  }

  panic!("expected object property {name}")
}

#[test]
#[should_panic(expected = "Key \"button.primary\" must not contain the \".\" character")]
fn flatten_nested_vars_throws_on_dotted_keys() {
  let input = IndexMap::from_iter([(
    "button.primary".to_string(),
    NestedVarsValue::Str("red".to_string()),
  )]);

  let _ = flatten_nested_vars_config(&input);
}

#[test]
fn unflattened_object_converts_back_to_nested_ast() {
  let result = unflatten_object(&flat_styles(vec![
    (
      "spacing.sm",
      FlatCompiledStylesValue::String("4".to_string()),
    ),
    ("enabled", FlatCompiledStylesValue::Bool(true)),
    ("nullable", FlatCompiledStylesValue::Null),
  ]));

  let ast = convert_unflattened_object_to_ast(&builder(), &result);

  assert_eq!(
    lit_number(object_prop(object_prop(&ast, "spacing"), "sm")),
    4.0
  );
  match object_prop(&ast, "enabled") {
    Expr::BooleanLiteral(value) => assert!(value.value),
    _ => panic!("expected bool literal"),
  }
  assert!(matches!(
    object_prop(&ast, "nullable"),
    Expr::NullLiteral(_)
  ));
}

fn conditional(entries: Vec<(&str, NestedVarsValue)>) -> NestedVarsValue {
  NestedVarsValue::Conditional(
    entries
      .into_iter()
      .map(|(key, value)| (key.to_string(), value))
      .collect(),
  )
}

fn s(value: &str) -> NestedVarsValue {
  NestedVarsValue::Str(value.to_string())
}

fn unflattened_object(
  value: &UnflattenedCompiledStylesValue,
) -> &IndexMap<String, UnflattenedCompiledStylesValue> {
  match value {
    UnflattenedCompiledStylesValue::Object(map) => map,
    UnflattenedCompiledStylesValue::Leaf(_) => panic!("expected nested object"),
  }
}

fn unflattened_leaf_string(value: &UnflattenedCompiledStylesValue) -> String {
  match value {
    UnflattenedCompiledStylesValue::Leaf(value) => match value.as_ref() {
      FlatCompiledStylesValue::String(s) => s.clone(),
      _ => panic!("expected string leaf"),
    },
    UnflattenedCompiledStylesValue::Object(_) => panic!("expected leaf, got object"),
  }
}

#[test]
fn flattens_a_deeply_nested_object_3_levels() {
  let input = IndexMap::from_iter([(
    "button".to_string(),
    namespace(vec![
      ("primary", namespace(vec![("background", s("#00FF00"))])),
      ("secondary", namespace(vec![("background", s("#CCCCCC"))])),
    ]),
  )]);
  let result = flatten_nested_vars_config(&input);
  assert_eq!(result.len(), 2);
  assert_eq!(lit_string(&result["button.primary.background"]), "#00FF00");
  assert_eq!(
    lit_string(&result["button.secondary.background"]),
    "#CCCCCC"
  );
}

#[test]
fn flattens_4_levels_deep() {
  let input = IndexMap::from_iter([(
    "a".to_string(),
    namespace(vec![(
      "b",
      namespace(vec![("c", namespace(vec![("d", s("value"))]))]),
    )]),
  )]);
  let result = flatten_nested_vars_config(&input);
  assert_eq!(lit_string(&result["a.b.c.d"]), "value");
  assert_eq!(result.len(), 1);
}

#[test]
fn stops_at_deeply_nested_conditional_at_rule_values() {
  let inner_cond = conditional(vec![
    ("default", s("lightblue")),
    ("@supports (color: oklch(0 0 0))", s("oklch(0.7 -0.3 -0.4)")),
  ]);
  let outer_cond = conditional(vec![
    ("default", s("blue")),
    ("@media (prefers-color-scheme: dark)", inner_cond),
  ]);
  let input = IndexMap::from_iter([(
    "button".to_string(),
    namespace(vec![("primary", namespace(vec![("color", outer_cond)]))]),
  )]);
  let result = flatten_nested_vars_config(&input);
  assert_eq!(result.len(), 1);
  assert!(result.contains_key("button.primary.color"));
}

#[test]
#[should_panic(expected = "Key \"color.brand\" must not contain the \".\" character")]
fn string_throws_on_keys_containing_dots() {
  let input = IndexMap::from_iter([(
    "color.brand".to_string(),
    NestedStringValue::Str("var(--x1)".to_string()),
  )]);
  let _ = flatten_nested_string_config(&input);
}

#[test]
fn handles_deeply_nested_keys_4_levels() {
  let result = unflatten_object(&flat_styles(vec![(
    "a.b.c.d",
    FlatCompiledStylesValue::String("deep".to_string()),
  )]));
  let a = unflattened_object(&result["a"]);
  let b = unflattened_object(&a["b"]);
  let c = unflattened_object(&b["c"]);
  assert_eq!(unflattened_leaf_string(&c["d"]), "deep");
}

/// The nested key wins: the leaf is what the flat spelling of the same name would write.
#[test]
fn a_nested_key_replaces_the_leaf_of_the_same_name() {
  let result = unflatten_object(&flat_styles(vec![
    (
      "button",
      FlatCompiledStylesValue::String("var(--x1)".to_string()),
    ),
    (
      "button.primary",
      FlatCompiledStylesValue::String("var(--x2)".to_string()),
    ),
  ]));

  match &result["button"] {
    UnflattenedCompiledStylesValue::Object(map) => {
      assert_eq!(map.keys().cloned().collect::<Vec<_>>(), ["primary"]);
    },
    other => panic!("the key names no object: {other:?}"),
  }
}
