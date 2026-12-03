use super::super::*;
use stylex_oxc_ast::ast::{ArrowFunctionExpression as ArrowExpr, BindingPattern};
use stylex_state::types::{EvaluatedFunction, EvaluationFailure};

/// The parameters of `arrow` when each is a plain name with no default value, as SWC's
/// `Pat::Ident` was, and there is no rest parameter.
fn plain_params<'a>(arrow: &ArrowExpr<'a>) -> Option<Vec<Id<'a>>> {
  if arrow.params.rest.is_some() {
    return None;
  }
  arrow
    .params
    .items
    .iter()
    .map(|p| match (&p.pattern, &p.initializer) {
      (BindingPattern::BindingIdentifier(id), None) => Some(id.to_id()),
      _ => None,
    })
    .collect()
}

pub(in super::super) fn evaluate<'a>(
  arrow: &ArrowExpr<'a>,
  path: &Expr<'a>,
  state: &mut EvaluationState<'a>,
) -> Option<EvaluateResultValue<'a>> {
  if arrow.r#async {
    return deopt(
      path,
      state,
      &unsupported_expression("ArrowFunctionExpression"),
    );
  }
  arrow.get_expression()?;
  let params = plain_params(arrow)?;
  // The arrow the callback keeps is an arena clone owned by no tree.
  let original: &'a ArrowExpr<'a> = alloc_keep(arrow, state.allocator);
  let invoked = original;
  let captured = state.functions.clone();
  let invoke_with_overlays = Rc::new(
    move |args: Vec<EvaluateResultValue<'a>>,
          traversal: &mut StateManager<'a>,
          overlays: &rustc_hash::FxHashMap<Id<'a>, EvaluateResultValue<'a>>| {
      let mut functions = (*captured).clone();
      for (id, value) in overlays {
        let value = value.clone();
        functions.bindings.insert(
          *id,
          Box::new(FunctionConfigType::Regular(FunctionConfig {
            fn_ptr: FunctionType::ValueMapper(Rc::new(move || value.clone())),
            takes_path: false,
          })),
        );
      }
      for (index, id) in params.iter().enumerate() {
        let value = args
          .get(index)
          .cloned()
          .unwrap_or_else(|| js_undefined(traversal.allocator()));
        functions.bindings.insert(
          *id,
          Box::new(FunctionConfigType::Regular(FunctionConfig {
            fn_ptr: FunctionType::ValueMapper(Rc::new(move || value.clone())),
            takes_path: false,
          })),
        );
      }
      let Some(body) = invoked.get_expression() else {
        return Err(EvaluationFailure {
          message: unsupported_expression("ArrowFunctionExpression"),
          span: invoked.span,
          plain: false,
        });
      };

      let model_before = stylex_js::native::model_refusal_epoch();
      let result = evaluate_with_functions(body, traversal, Rc::new(functions));
      match result.value {
        Some(value) if result.confident => Ok(value),
        _ => Err(EvaluationFailure {
          message: result
            .reason
            .unwrap_or_else(|| unsupported_expression("ArrowFunctionExpression")),
          span: result.deopt.map_or(body.span(), GetSpan::span),
          // Resource refusal is terminal evaluator control flow, not an author's evaluated-arrow exception.
          plain: !stylex_js::native::budget_exhausted()
            && stylex_js::native::model_refusal_epoch() == model_before,
        }),
      }
    },
  );
  let delegated = invoke_with_overlays.clone();
  let invoke = Rc::new(
    move |args: Vec<EvaluateResultValue<'a>>, state: &mut StateManager<'a>| {
      delegated(args, state, &rustc_hash::FxHashMap::default())
    },
  );
  Some(EvaluateResultValue::Callback(Rc::new(EvaluatedFunction {
    original,
    invoke,
    invoke_with_overlays,
    budget: stylex_js::native::capture_budget_lease(),
  })))
}
