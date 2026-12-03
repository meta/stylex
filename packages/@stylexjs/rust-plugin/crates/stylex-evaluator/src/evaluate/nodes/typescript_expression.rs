use super::super::*;

pub(in super::super) fn evaluate<'a>(
  expr: &Expr<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> Option<EvaluateResultValue<'a>> {
  evaluate_cached(expr, state, traversal_state, fns)
}
