use super::super::*;
use stylex_oxc_ast::ast::AwaitExpression as AwaitExpr;

pub(in super::super) fn evaluate<'a>(
  await_expr: &AwaitExpr<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> Option<EvaluateResultValue<'a>> {
  evaluate_cached(&await_expr.argument, state, traversal_state, fns)
}
