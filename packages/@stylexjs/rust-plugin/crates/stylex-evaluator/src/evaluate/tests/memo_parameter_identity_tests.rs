//! Distinct retained callback binding maps must never share a memo answer.
use super::*;
use crate::tests::scaffolding::parse_expr_in;
use stylex_ast::ast::factories::create_ident;
use stylex_oxc_ast::testing::test_allocator;

fn parameter(allocator: &'static Allocator, value: f64) -> Box<FunctionConfigType<'static>> {
  Box::new(FunctionConfigType::Regular(FunctionConfig {
    fn_ptr: FunctionType::ValueMapper(Rc::new(move || {
      expr_value(
        allocator,
        create_number_expr(&AstBuilder::new(allocator), value),
      )
    })),
    takes_path: false,
  }))
}
fn map(
  b: &AstBuilder<'static>,
  a: &FunctionConfigType<'static>,
  c: &FunctionConfigType<'static>,
) -> FunctionMap<'static> {
  let mut functions = FunctionMap::default();
  functions
    .bindings
    .insert(create_ident(b, "total").to_id(), Box::new(a.clone()));
  functions
    .bindings
    .insert(create_ident(b, "x").to_id(), Box::new(c.clone()));
  functions
}
#[test]
fn memo_distinct_retained_parameter_contexts_do_not_reuse_a_wrong_value() {
  let allocator = test_allocator();
  let builder = AstBuilder::new(allocator);
  // Keep allocations alive to isolate aggregate identity collisions from address recycling.
  let parameters: Vec<_> = (0..32).map(|n| parameter(allocator, n as f64)).collect();
  let mut collision = None;
  for a in 0..parameters.len() {
    for b in a + 1..parameters.len() {
      let first = Rc::new(map(&builder, &parameters[a], &parameters[b]));
      let second = Rc::new(map(&builder, &parameters[b], &parameters[a]));
      if first.memo_fingerprint() == second.memo_fingerprint() {
        collision = Some((first, second, a as f64, b as f64));
        break;
      }
    }
    if collision.is_some() {
      break;
    }
  }
  let (first, second, a, b) = collision.expect("retained pointer-sum permutation collision");
  assert_ne!(first, second);
  // Unbound parse output carries no contexts, like the SWC identifiers the test built.
  let expr = parse_expr_in(allocator, "total - x");
  let mut traversal = StateManager::new(allocator, Default::default());
  let first_result = evaluate_with_functions(&expr, &mut traversal, first);
  let second_result = evaluate_with_functions(&expr, &mut traversal, second);
  for (result, expected) in [(first_result, a - b), (second_result, b - a)] {
    assert!(result.confident, "{:?}", result.reason);
    let Some(EvaluateResultValue::Expr(Expr::NumericLiteral(number))) = result.value else {
      panic!("numeric difference")
    };
    assert_eq!(
      number.value, expected,
      "retained parameter-map collision reused another invocation's value"
    );
  }
}
