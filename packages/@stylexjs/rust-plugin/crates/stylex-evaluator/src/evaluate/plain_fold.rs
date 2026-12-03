//! Plain style data folded without the evaluator's machinery.

use super::*;
use stylex_ast::ast::plain::{PlainObject, PlainShape};

/// What [`evaluate_with_functions`] folds `path` to when `path` is plain style data
/// ([`PlainObject`]), read without folding it, with the same effects on
/// `traversal_state`. `None`, having done nothing, when `path` is not plain data or
/// its fold could refuse.
///
/// Such a fold queues no effects, warns about nothing, never reaches the memo (object
/// and literal folds skip it) and enforces no result limits. It charges one unit of
/// fuel per literal against a fresh budget of at least [`stylex_js::native::MAX_FUEL`],
/// and descends one level per nested object, refusing at the depth ceiling.
pub fn fold_plain_object<'b, 'a>(
  path: &'b Expr<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &Rc<FunctionMap<'a>>,
) -> Option<PlainObject<'b, 'a>> {
  // Only a fold that owns a fresh budget at the top level.
  if traversal_state.evaluation_depth != 0 || stylex_js::native::has_active_evaluation() {
    return None;
  }
  let mut shape = PlainShape::default();
  let object = PlainObject::read(path, &mut shape)?;
  if shape.literals >= stylex_js::native::MAX_FUEL
    || shape.depth >= traversal_state.evaluation_ceiling()
  {
    return None;
  }

  // The writes the fold makes: the function map kept, the depth refusal cleared at the
  // top level, and whatever was queued replayed.
  traversal_state.keep_evaluation_functions(Rc::clone(fns));
  traversal_state.depth_refused = false;
  traversal_state.replay_queued_evaluation_effects();

  Some(object)
}

/// [`nodes::object_expression::evaluate`] for plain data: the object it folds to, built
/// without folding each property, with the same effects. `None`, having done nothing,
/// when the object is not plain data or a property's fold could refuse.
///
/// Each property of the object is folded by [`evaluate_with_functions`] inside the
/// active budget. For a literal that scales the budget to the input, narrows its depth
/// limit to the ceiling, keeps the state's function map, charges one unit of fuel and
/// replays queued effects; a nested object descends one level, refusing at the ceiling.
/// Done once for the whole object, these writes leave the same state: scaling and
/// narrowing are idempotent for one input, the map is kept once, the charges add up,
/// and nothing is queued between replays. A literal fold that cannot charge refuses, so
/// the object must have fuel for every literal.
pub(crate) fn plain_object_lane<'a>(
  object: &ObjectLit<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
) -> Option<EvaluateResultValue<'a>> {
  #[cfg(test)]
  if !PLAIN_LANE.get() {
    return None;
  }
  // The input every nested fold scales the budget to; without a source file each fold
  // would scale it by its own span instead.
  let bytes = traversal_state.input_source_file.as_ref()?.src.len();
  if !stylex_js::native::has_active_evaluation() {
    return None;
  }
  let mut shape = PlainShape::default();
  let plain = PlainObject::read_literal(object, &mut shape)?;
  // A nested object `k` levels down checks `evaluation_depth + k - 1` against the ceiling.
  if traversal_state.evaluation_depth + shape.depth > traversal_state.evaluation_ceiling()
    || !stylex_js::native::can_charge_work(shape.literals)
  {
    return None;
  }

  if !plain.props.is_empty() {
    stylex_js::native::with_evaluation_sized(bytes, || {
      stylex_js::native::set_result_depth_limit(traversal_state.evaluation_ceiling());
    });
    traversal_state.keep_evaluation_functions(Rc::clone(&state.functions));
    stylex_js::native::charge_work(shape.literals)?;
    traversal_state.replay_queued_evaluation_effects();
  }

  Some(expr_value(state.allocator, plain.rebuild(&state.builder())))
}

#[cfg(test)]
thread_local! {
  /// Off in tests that compare the lane with the folds it stands for.
  pub(crate) static PLAIN_LANE: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

#[cfg(test)]
#[path = "tests/plain_fold_tests.rs"]
mod plain_fold_tests;
