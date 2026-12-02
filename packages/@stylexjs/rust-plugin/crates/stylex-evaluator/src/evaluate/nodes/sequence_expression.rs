use super::super::*;
use stylex_oxc_ast::ast::SequenceExpression as SeqExpr;

/// A sequence is worth its last operand, which is what the language answers.
pub(in super::super) fn evaluate<'a>(
  sec: &SeqExpr<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> Option<EvaluateResultValue<'a>> {
  sec
    .expressions
    .last()
    .and_then(|expr| evaluate_cached(expr, state, traversal_state, fns))
}
