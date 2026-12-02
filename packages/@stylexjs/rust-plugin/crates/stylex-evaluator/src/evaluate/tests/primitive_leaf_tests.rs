//! Primitive literals cost fuel but no recursive AST level or memo work.
use super::{AstBuilder, EvaluationState, Expr, FunctionMap, StateManager, evaluate_cached};
use crate::evaluate::source_evaluation::evaluate_source_with_ceiling;
use stylex_ast::ast::convertors::create_number_expr;
use stylex_oxc_ast::testing::test_allocator;

#[test]
fn primitive_leaf_receiver_does_not_make_a_one_level_trim_call_fail() {
  let result = evaluate_source_with_ceiling("' x '.trim()", 1);
  assert!(result.confident, "{:?}", result.reason);
  let value = match result.value.as_ref().and_then(|value| value.as_expr()) {
    Some(Expr::StringLiteral(lit)) => lit.value.as_str(),
    _ => None,
  };
  assert_eq!(value, Some("x"));
}
#[test]
fn primitive_leaf_respects_an_already_refused_state() {
  let allocator = test_allocator();
  let mut state = EvaluationState::new(allocator);
  let mut traversal = StateManager::new(allocator, Default::default());
  let expr = create_number_expr(&AstBuilder::new(allocator), 3.0);
  assert!(evaluate_cached(&expr, &mut state, &mut traversal, &FunctionMap::default()).is_some());
  state.confident = false;
  assert!(evaluate_cached(&expr, &mut state, &mut traversal, &FunctionMap::default()).is_none());
}
#[test]
fn primitive_leaf_cannot_refund_or_ignore_exhausted_work() {
  stylex_js::native::with_evaluation(|| {
    let _: Option<()> = stylex_js::native::refuse_resource();
    let allocator = test_allocator();
    let mut state = EvaluationState::new(allocator);
    let value = evaluate_cached(
      &create_number_expr(&AstBuilder::new(allocator), 3.0),
      &mut state,
      &mut StateManager::new(allocator, Default::default()),
      &FunctionMap::default(),
    );
    assert!(value.is_none());
    assert!(!state.confident);
  });
}
#[test]
fn primitive_leaf_preserves_wtf8_and_unsupported_literal_refusals() {
  let result = evaluate_source_with_ceiling("'\\uD800'", 1);
  let Some(Expr::StringLiteral(value)) = result.value.as_ref().and_then(|value| value.as_expr())
  else {
    panic!("string literal must retain its value")
  };
  // One lone surrogate is one code point and one UTF-16 unit.
  assert_eq!(
    value
      .value
      .encode_utf16()
      .map(u32::from)
      .collect::<Vec<_>>(),
    vec![0xD800]
  );
  for source in ["1n", "/x/"] {
    assert!(
      !evaluate_source_with_ceiling(source, 8).confident,
      "unsupported literal accepted: {source}"
    );
  }
}
