use super::*;
use stylex_state::types::{EvaluationCallback, EvaluationFailure};
pub fn evaluate_function_in_scope<'a>(
  function: &EvaluationCallback<'a>,
  args: Vec<EvaluateResultValue<'a>>,
  state: &mut StateManager<'a>,
  span: Span,
  overlays: &rustc_hash::FxHashMap<Id<'a>, EvaluateResultValue<'a>>,
) -> Result<EvaluateResultValue<'a>, EvaluationFailure> {
  evaluate_function_in_scope_observed(function, args, state, span, overlays, None)
}
/// Install observation only after entering the stored counter ledger.
pub fn evaluate_function_in_scope_observed<'a>(
  function: &EvaluationCallback<'a>,
  args: Vec<EvaluateResultValue<'a>>,
  state: &mut StateManager<'a>,
  span: Span,
  overlays: &rustc_hash::FxHashMap<Id<'a>, EvaluateResultValue<'a>>,
  observer: Option<MemberReadObserver>,
) -> Result<EvaluateResultValue<'a>, EvaluationFailure> {
  let operation = || {
    let invoke = || {
      stylex_js::native::with_callsite(span.start, || {
        (function.invoke_with_overlays)(args, state, overlays)
      })
    };
    match observer {
      Some(observer) => super::member_observer::with_member_read_observer(observer, invoke),
      None => invoke(),
    }
  };
  match function.budget.as_ref().and_then(|lease| lease.upgrade()) {
    Some(budget) => stylex_js::native::with_captured_evaluation(&budget, operation),
    None => stylex_js::native::with_evaluation(operation),
  }
}
