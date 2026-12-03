//! Tests type names for primitive, compiler-held and unsupported values.

use super::*;
use crate::evaluate::source_evaluation::{leak, test_builder};
use stylex_ast::ast::convertors::{create_big_int_expr, create_null_expr};
use stylex_ast::ast::factories::{create_array_expression, create_object_expression};

#[track_caller]
fn kind_of(value: EvaluateResultValue) -> &'static str {
  match type_of(&value) {
    Some(kind) => kind,
    None => panic!("expected a kind name for {:?}", value),
  }
}

#[test]
fn a_big_integer_reads_as_its_own_kind() {
  let big_integer = create_big_int_expr(&test_builder(), "1");

  assert_eq!(kind_of(EvaluateResultValue::Expr(&big_integer)), "bigint");
}

#[test]
fn an_expression_reads_as_the_object_or_function_it_is() {
  let b = test_builder();
  assert_eq!(
    kind_of(EvaluateResultValue::Expr(leak(create_null_expr(&b)))),
    "object"
  );
  assert_eq!(
    kind_of(EvaluateResultValue::Expr(leak(create_object_expression(
      &b,
      vec![]
    )))),
    "object"
  );
  assert_eq!(
    kind_of(EvaluateResultValue::Expr(leak(create_array_expression(
      &b,
      vec![]
    )))),
    "object"
  );
  assert_eq!(
    kind_of(EvaluateResultValue::Expr(leak(fold_placeholder_function(
      &b
    )))),
    "function"
  );
}
