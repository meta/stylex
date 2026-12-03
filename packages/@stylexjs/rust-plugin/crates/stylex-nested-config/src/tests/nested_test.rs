//! Tests for the nested-config converters. Inputs are written as object
//! literals and converted the way the transform converts evaluated values.

use crate::nested::{
  NestedVarsValue, flatten_nested_consts_config, flatten_nested_overrides_config, is_vars_leaf,
  object_to_nested_consts_config, object_to_nested_string_config, object_to_nested_vars_config,
  to_vars_config_value, value_with_default_to_node,
};
type IndexMap<K, V> = indexmap::IndexMap<K, V, rustc_hash::FxBuildHasher>;
use stylex_ast::ast::values::Numbering;
use stylex_enums::{css_syntax::CSSSyntax, value_with_default::ValueWithDefault};
use stylex_oxc_ast::{ast::Expression, testing::parse_expr};
use stylex_structures::base_css_type::BaseCSSType;
use stylex_structures::nested::{NestedConstsValue, NestedStringValue};
use stylex_values::{Object, Value};

// ---------- helpers ----------

/// The folded object the object literal `source` stands for.
fn object(source: &str) -> Object {
  match parse_expr(&format!("({source})")) {
    Expression::ParenthesizedExpression(paren) => match &paren.expression {
      Expression::ObjectExpression(o) => Numbering::default().object(o),
      other => panic!("`{source}` is not an object literal: {other:?}"),
    },
    other => panic!("`{source}` did not parse parenthesized: {other:?}"),
  }
}

fn simple_css_type() -> BaseCSSType {
  let mut values = IndexMap::default();
  values.insert(
    "default".to_string(),
    ValueWithDefault::String("red".into()),
  );
  BaseCSSType {
    value: ValueWithDefault::Map(values),
    syntax: CSSSyntax::Color,
  }
}

// ---------- NestedVarsValue + is_vars_leaf ----------

#[test]
fn nested_vars_is_leaf_for_str_csstype_conditional() {
  assert!(is_vars_leaf(&NestedVarsValue::Str("v".into())));
  assert!(is_vars_leaf(&NestedVarsValue::CssType(simple_css_type())));
  assert!(is_vars_leaf(&NestedVarsValue::Conditional(
    IndexMap::default()
  )));
}

#[test]
fn nested_vars_is_not_leaf_for_namespace() {
  assert!(!is_vars_leaf(&NestedVarsValue::Namespace(
    IndexMap::default()
  )));
}

// ---------- to_vars_config_value ----------

#[test]
fn to_vars_config_value_css_type_into_object() {
  let e = to_vars_config_value(&NestedVarsValue::CssType(simple_css_type()));
  assert!(e.value.is_object());
}

// ---------- flatten_nested_*_config ----------

#[test]
fn flatten_nested_overrides_config_csstype_uses_value_with_default() {
  let mut top = IndexMap::default();
  top.insert("a".to_string(), NestedVarsValue::CssType(simple_css_type()));
  let out = flatten_nested_overrides_config(&top);
  assert!(out.contains_key("a"));
  assert!(out.get("a").is_some_and(|node| node.value.is_object()));
}

// ---------- object_to_nested_*_config ----------

#[test]
fn object_to_nested_vars_filters_unsupported_value_types() {
  // An identifier is not supported → filter_map returns None.
  let m = object_to_nested_vars_config(&object("{ a: oops }"));
  assert!(m.is_empty());
}

// ---------- is_css_type_object / is_conditional_object ----------

// ---------- value_with_default_to_node ----------

#[test]
fn value_with_default_to_node_number_emits_string() {
  let e = value_with_default_to_node(&ValueWithDefault::Number(2.5));
  match e.value {
    Value::String(s) => assert!(s.contains("2.5")),
    _ => panic!("expected a string"),
  }
}

// ---------- end-to-end via to_vars_config_value with literal/number/bool/null ----------

#[test]
fn vars_config_handles_literal_value_kinds_via_conditional_object() {
  // `{ default, @… }` is conditional; the @-values hit the number/boolean/null arms.
  let m = object_to_nested_vars_config(&object(
    r#"{ a: { default: "d", "@media a": 3, "@media b": true, "@media c": null } }"#,
  ));
  let Some(NestedVarsValue::Conditional(map)) = m.get("a") else {
    panic!("expected a conditional value");
  };
  let spelled: Vec<_> = map
    .iter()
    .map(|(key, value)| match value {
      NestedVarsValue::Str(text) => (key.as_str(), text.as_str()),
      other => panic!("expected a string, got {other:?}"),
    })
    .collect();
  assert_eq!(
    spelled,
    [
      ("default", "d"),
      ("@media a", "3"),
      ("@media b", "true"),
      ("@media c", "")
    ]
  );
}

#[test]
fn vars_config_handles_unsupported_value_via_conditional_nested_value() {
  // Ident inside the conditional → falls into the `_ =>` arm (empty string).
  let m = object_to_nested_vars_config(&object(r#"{ a: { default: "d", "@media x": ident } }"#));
  let Some(NestedVarsValue::Conditional(map)) = m.get("a") else {
    panic!("expected a conditional value");
  };
  assert_eq!(
    map.get("@media x"),
    Some(&NestedVarsValue::Str(String::new()))
  );
}

// ---------- additional coverage ----------

#[test]
fn nested_vars_as_namespace_returns_none_for_non_namespace_variants() {
  use stylex_structures::nested::NestedNamespace;
  assert!(NestedVarsValue::Str("x".into()).as_namespace().is_none());
  assert!(
    NestedVarsValue::CssType(simple_css_type())
      .as_namespace()
      .is_none()
  );
  assert!(
    NestedVarsValue::Conditional(IndexMap::default())
      .as_namespace()
      .is_none()
  );
}

#[test]
fn nested_vars_as_namespace_returns_map_for_namespace_variant() {
  use stylex_structures::nested::NestedNamespace;

  let value = NestedVarsValue::Namespace(IndexMap::default());

  assert!(value.as_namespace().is_some());
}

#[test]
#[should_panic(expected = "Nested namespace cannot be transformed as a vars leaf.")]
fn transform_vars_leaf_panics_for_namespace() {
  let _ = super::transform_vars_leaf(&NestedVarsValue::Namespace(IndexMap::default()));
}

#[test]
#[should_panic(expected = "Nested namespace cannot be transformed as an overrides leaf.")]
fn transform_overrides_leaf_panics_for_namespace() {
  let _ = super::transform_overrides_leaf(&NestedVarsValue::Namespace(IndexMap::default()));
}

#[test]
#[should_panic(expected = "Nested namespace cannot be transformed as a consts leaf.")]
fn flatten_nested_consts_leaf_panics_for_namespace() {
  let _ = super::flatten_nested_consts_leaf(&NestedConstsValue::Namespace(IndexMap::default()));
}

#[test]
fn object_to_nested_string_config_skips_non_str_non_object() {
  // Number lit isn't supported in string-only nesting → filtered.
  let m = object_to_nested_string_config(&object("{ n: { nope: 1 } }"));
  // The outer key still maps to a Namespace; only the inner entry is filtered.
  if let Some(NestedStringValue::Namespace(map)) = m.get("n") {
    assert!(!map.contains_key("nope"));
  } else {
    panic!("expected namespace");
  }
}

#[test]
fn object_to_nested_consts_config_skips_unsupported_value_types() {
  let m = object_to_nested_consts_config(&object("{ x: oops }"));
  assert!(m.is_empty());
}

#[test]
#[should_panic(expected = "must not contain")]
fn flatten_nested_consts_config_panics_on_key_with_dot() {
  let mut input = IndexMap::default();
  input.insert("a.b".to_string(), NestedConstsValue::Str("nope".into()));
  let _ = flatten_nested_consts_config(&input);
}
