use super::*;

use stylex_diagnostics::code_frame::frame_declaration_of;

/// Records the first refusal of a fold. It keeps the path the refusal is about (an arena
/// clone, contexts kept) and the reason.
pub(crate) fn deopt<'a>(
  path: &Expr<'a>,
  state: &mut EvaluationState<'a>,
  reason: &str,
) -> Option<EvaluateResultValue<'a>> {
  if state.confident {
    state.confident = false;
    state.deopt_path = Some(alloc_keep(path, state.allocator));
    state.deopt_reason = Some(reason.to_string());
  }

  None
}

pub(crate) fn deopt_at_declaration<'a>(
  path: &Expr<'a>,
  name: &str,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  reason: &str,
) -> Option<EvaluateResultValue<'a>> {
  if state.confident {
    frame_declaration_of(&Atom::from(name), path, traversal_state);
  }

  deopt(path, state, reason)
}
