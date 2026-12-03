//! Tests for AST factory functions that create expression nodes.

use stylex_oxc_ast::ast::{ArrayExpressionElement, Expression, ObjectPropertyKind};

use super::builder;
use crate::ast::{
  convertors::{create_number_expr, create_string_expr},
  factories::*,
};

#[test]
fn wrap_in_paren_ref_clones_and_wraps() {
  let b = builder();
  let expr = create_number_expr(b, 5.0);
  let wrapped = wrap_in_paren_ref(b, &expr);
  assert!(matches!(wrapped, Expression::ParenthesizedExpression(_)));
}

#[test]
fn create_string_array_prop_creates_array() {
  let prop = create_string_array_prop(builder(), "values", &["a", "b"]);
  let ObjectPropertyKind::ObjectProperty(prop) = prop else {
    panic!("Expected Prop");
  };
  assert!(matches!(prop.value, Expression::ArrayExpression(_)));
}

#[test]
fn create_boolean_prop_some() {
  let prop = create_boolean_prop(builder(), "enabled", Some(true));
  assert!(matches!(prop, ObjectPropertyKind::ObjectProperty(_)));
}

#[test]
fn create_number_expr_or_spread_creates() {
  let argument = create_number_expr_or_spread(builder(), 3.0);
  assert!(!argument.is_spread());
}

#[test]
fn create_array_and_spreaded_array() {
  let b = builder();
  let exprs = vec![create_string_expr(b, "a"), create_string_expr(b, "b")];
  let arr = create_array(b, &exprs);
  assert_eq!(arr.elements.len(), 2);
  assert!(!matches!(
    arr.elements[0],
    ArrayExpressionElement::SpreadElement(_)
  ));

  let spreaded = create_spreaded_array(b, &exprs);
  assert_eq!(spreaded.elements.len(), 2);
  assert!(matches!(
    spreaded.elements[0],
    ArrayExpressionElement::SpreadElement(_)
  ));
}

#[test]
fn create_null_var_declarator_works() {
  let b = builder();
  let decl = create_null_var_declarator(b, create_binding_ident(b, "y"));
  assert!(matches!(decl.init, Some(Expression::NullLiteral(_))));
}

#[test]
fn create_import_namespace_decl_names_its_source() {
  let b = builder();
  let stylex_oxc_ast::ast::Statement::ImportDeclaration(import) =
    create_import_namespace_decl(b, "stylex", "@stylexjs/stylex")
  else {
    panic!("not an import");
  };
  assert_eq!(import.source.value, "@stylexjs/stylex");
  assert_eq!(import.specifiers.as_ref().map(|s| s.len()), Some(1));
}
