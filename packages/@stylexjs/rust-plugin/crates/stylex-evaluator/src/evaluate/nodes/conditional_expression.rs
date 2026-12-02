use super::super::*;
use stylex_oxc_ast::ast::ConditionalExpression as CondExpr;

pub(in super::super) fn evaluate<'a>(
  cond: &CondExpr<'a>,
  path: &Expr<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> Option<EvaluateResultValue<'a>> {
  let test_value = evaluate_cached(&cond.test, state, traversal_state, fns)?;

  let takes_the_consequent = match super::super::truthiness::truthy(&test_value, traversal_state) {
    Ok(value) => value,
    Err(error) => return deopt(path, state, &error.message),
  };

  match takes_the_consequent {
    true => evaluate_cached(&cond.consequent, state, traversal_state, fns),
    false => evaluate_cached(&cond.alternate, state, traversal_state, fns),
  }
}
