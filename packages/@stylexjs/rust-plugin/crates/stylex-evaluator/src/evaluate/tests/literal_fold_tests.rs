//! The literal shortcut of `evaluate_with_functions` against the fresh-state fold it skips.

use super::*;
use crate::tests::scaffolding::parse_expr_in;
use stylex_oxc_ast::testing::test_allocator;
use stylex_structures::stylex_options::StyleXOptions;

/// What a fold answers and what it leaves in the budget.
type Outcome = (
  bool,
  String,
  Option<String>,
  Option<Span>,
  Option<usize>,
  Option<String>,
  bool,
);

fn fold(source: &str, spare: usize, shortcut: bool, nested: bool) -> Outcome {
  let allocator = test_allocator();
  let expr = parse_expr_in(allocator, source);
  let mut traversal_state = StateManager::new(allocator, StyleXOptions::default());
  if nested {
    traversal_state.evaluation_depth = 1;
  }
  let fns = Rc::new(FunctionMap::default());
  stylex_js::native::with_evaluation_sized(0, || {
    let total = stylex_js::native::work_remaining().expect("a budget");
    stylex_js::native::charge_work(total - spare).expect("fuel to burn");
    let result = if shortcut {
      evaluate_with_functions_inner(&expr, &mut traversal_state, Rc::clone(&fns))
    } else {
      traversal_state.keep_evaluation_functions(Rc::clone(&fns));
      fold_with_fresh_state(&expr, &mut traversal_state, Rc::clone(&fns))
    };
    (
      result.confident,
      format!("{:?}", result.value),
      result.reason.clone(),
      result.deopt.map(|deopt| deopt.span()),
      stylex_js::native::work_remaining(),
      stylex_js::native::quota_refusal().map(|refusal| format!("{refusal:?}")),
      stylex_js::native::budget_exhausted(),
    )
  })
}

/// At every fuel level around empty, at the top and nested, the shortcut answers, charges and
/// refuses as the fresh-state fold does.
#[test]
fn the_literal_shortcut_matches_the_fresh_state_fold() {
  for source in ["'a'", "1", "true", "null", "(('x'))", "-1", "`t`", "a"] {
    for spare in [0, 1, 2, 10] {
      for nested in [false, true] {
        assert_eq!(
          fold(source, spare, true, nested),
          fold(source, spare, false, nested),
          "{source} with {spare} left, nested {nested}"
        );
      }
    }
  }
}

/// With no fuel left, a literal refuses for the budget, as before.
#[test]
fn a_literal_refuses_on_an_empty_budget() {
  let (confident, _, reason, ..) = fold("'a'", 0, true, false);
  assert!(!confident);
  assert_eq!(
    reason.as_deref(),
    Some("Static evaluation exceeded its resource limit.")
  );
}
