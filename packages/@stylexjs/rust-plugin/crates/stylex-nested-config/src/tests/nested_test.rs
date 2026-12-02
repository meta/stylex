//! Tests for the AST-aware nested-config converters.

use crate::nested::{
  NestedVarsValue, flatten_nested_consts_config, flatten_nested_overrides_config, is_vars_leaf,
  object_lit_to_nested_consts_config, object_lit_to_nested_string_config,
  object_lit_to_nested_vars_config, to_vars_config_value, value_with_default_to_expr,
};
use indexmap::IndexMap;
use stylex_enums::{css_syntax::CSSSyntax, value_with_default::ValueWithDefault};
use stylex_oxc_ast::{
  AstBuilder,
  ast::{Expression as Expr, ObjectExpression as ObjectLit},
  testing::{parse_expr, test_allocator},
};
use stylex_structures::base_css_type::BaseCSSType;
use stylex_structures::nested::{NestedConstsValue, NestedStringValue};

// ---------- helpers ----------

fn b() -> &'static AstBuilder<'static> {
  Box::leak(Box::new(AstBuilder::new(test_allocator())))
}

/// The object literal `source` spells. SWC's tests built these objects by hand.
fn obj(source: &str) -> &'static ObjectLit<'static> {
  let expr: &'static Expr<'static> = Box::leak(Box::new(parse_expr(&format!("({source})"))));
  match expr.without_parentheses() {
    Expr::ObjectExpression(object) => object,
    other => panic!("`{source}` is not an object: {other:?}"),
  }
}

fn simple_css_type() -> BaseCSSType {
  let mut values = IndexMap::new();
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
  assert!(is_vars_leaf(&NestedVarsValue::Conditional(IndexMap::new())));
}

#[test]
fn nested_vars_is_not_leaf_for_namespace() {
  assert!(!is_vars_leaf(&NestedVarsValue::Namespace(IndexMap::new())));
}

// ---------- to_vars_config_value ----------

#[test]
fn to_vars_config_value_css_type_into_expr() {
  let e = to_vars_config_value(b(), &NestedVarsValue::CssType(simple_css_type()));
  assert!(matches!(e, Expr::ObjectExpression(_)));
}

// ---------- flatten_nested_*_config ----------

#[test]
fn flatten_nested_overrides_config_csstype_uses_value_with_default() {
  let mut top = IndexMap::new();
  top.insert("a".to_string(), NestedVarsValue::CssType(simple_css_type()));
  let out = flatten_nested_overrides_config(b(), &top);
  assert!(out.contains_key("a"));
  assert!(matches!(out.get("a"), Some(Expr::ObjectExpression(_))));
}

// ---------- object_lit_to_nested_*_config ----------

#[test]
fn object_lit_to_nested_vars_filters_unsupported_value_types() {
  // Expr::Ident is not supported → filter_map returns None.
  let o = obj("{ a: oops }");
  let m = object_lit_to_nested_vars_config(b(), o);
  assert!(m.is_empty());
}

// ---------- is_css_type_object / is_conditional_object ----------

// ---------- value_with_default_to_expr ----------

#[test]
fn value_with_default_to_expr_number_emits_string_expr() {
  let e = value_with_default_to_expr(b(), &ValueWithDefault::Number(2.5));
  match e {
    Expr::StringLiteral(s) => assert!(s.value.as_str().unwrap().contains("2.5")),
    _ => panic!("expected string expr"),
  }
}

// ---------- end-to-end via to_vars_config_value with literal/number/bool/null ----------

#[test]
fn vars_config_handles_literal_value_kinds_via_conditional_object() {
  // `{ default, @… }` is conditional; the @-values hit the Lit::Num/Bool/Null arms.
  let outer = obj("{ a: { default: 'd', '@media a': 3, '@media b': true, '@media c': null } }");
  let m = object_lit_to_nested_vars_config(b(), outer);
  assert!(matches!(m.get("a"), Some(NestedVarsValue::Conditional(_))));
}

#[test]
fn vars_config_handles_unsupported_value_via_conditional_nested_value() {
  // Ident inside the conditional → falls into the `_ =>` arm (empty string).
  let outer = obj("{ a: { default: 'd', '@media x': ident } }");
  let m = object_lit_to_nested_vars_config(b(), outer);
  assert!(matches!(m.get("a"), Some(NestedVarsValue::Conditional(_))));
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
    NestedVarsValue::Conditional(IndexMap::new())
      .as_namespace()
      .is_none()
  );
}

#[test]
fn nested_vars_as_namespace_returns_map_for_namespace_variant() {
  use stylex_structures::nested::NestedNamespace;

  let value = NestedVarsValue::Namespace(IndexMap::new());

  assert!(value.as_namespace().is_some());
}

#[test]
#[should_panic(expected = "Nested namespace cannot be transformed as a vars leaf.")]
fn transform_vars_leaf_panics_for_namespace() {
  let _ = super::transform_vars_leaf(b(), &NestedVarsValue::Namespace(IndexMap::new()));
}

#[test]
#[should_panic(expected = "Nested namespace cannot be transformed as an overrides leaf.")]
fn transform_overrides_leaf_panics_for_namespace() {
  let _ = super::transform_overrides_leaf(b(), &NestedVarsValue::Namespace(IndexMap::new()));
}

#[test]
#[should_panic(expected = "Nested namespace cannot be transformed as a consts leaf.")]
fn flatten_nested_consts_leaf_panics_for_namespace() {
  let _ = super::flatten_nested_consts_leaf(b(), &NestedConstsValue::Namespace(IndexMap::new()));
}

#[test]
fn object_lit_to_nested_string_config_skips_non_str_non_object() {
  // Number lit isn't supported in string-only nesting → filtered.
  let outer = obj("{ n: { nope: 1 } }");
  let m = object_lit_to_nested_string_config(b(), outer);
  // The outer key still maps to a Namespace; only the inner entry is filtered.
  if let Some(NestedStringValue::Namespace(map)) = m.get("n") {
    assert!(!map.contains_key("nope"));
  } else {
    panic!("expected namespace");
  }
}

#[test]
fn object_lit_to_nested_consts_config_skips_unsupported_value_types() {
  let outer = obj("{ x: oops }");
  let m = object_lit_to_nested_consts_config(b(), outer);
  assert!(m.is_empty());
}

#[test]
#[should_panic(expected = "must not contain")]
fn flatten_nested_consts_config_panics_on_key_with_dot() {
  let mut input = IndexMap::new();
  input.insert("a.b".to_string(), NestedConstsValue::Str("nope".into()));
  let _ = flatten_nested_consts_config(b(), &input);
}
