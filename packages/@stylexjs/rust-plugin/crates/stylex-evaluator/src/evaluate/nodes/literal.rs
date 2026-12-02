use super::super::*;

pub(in super::super) fn evaluate<'a>(
  lit_path: &Expr<'a>,
  state: &EvaluationState<'a>,
) -> Option<EvaluateResultValue<'a>> {
  Some(kept_expr_value(state.allocator, lit_path))
}
