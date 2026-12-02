use super::super::*;
use stylex_ast::ast::factories::create_unary_expr;
use stylex_macros::deopt_unsupported;
use stylex_oxc_ast::{ast::UnaryExpression as UnaryExpr, ops::UnaryOp};

pub(in super::super) fn evaluate<'a>(
  unary: &UnaryExpr<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> Option<EvaluateResultValue<'a>> {
  let op = UnaryOp::from(unary.operator);
  let allocator = state.allocator;
  let b = state.builder();
  // `void x` is `undefined` whatever `x` is, so the operand is never evaluated and an operand that would have deopted cannot deopt this.
  if op == UnaryOp::Void {
    return Some(js_undefined(allocator));
  }

  let argument = &unary.argument;

  if op == UnaryOp::TypeOf {
    let bare = normalize_expr(argument);

    if matches!(
      bare,
      Expr::FunctionExpression(_) | Expr::ClassExpression(_) | Expr::ArrowFunctionExpression(_)
    ) {
      return Some(expr_value(allocator, create_string_expr(&b, "function")));
    }
  }

  let mut arg = evaluate_cached(argument, state, traversal_state, fns)?;
  if matches!(op, UnaryOp::Plus | UnaryOp::Minus | UnaryOp::Tilde)
    && matches!(
      arg,
      EvaluateResultValue::Object(_)
        | EvaluateResultValue::SharedArray(_)
        | EvaluateResultValue::NativeArray(_)
        | EvaluateResultValue::Vec(_)
        | EvaluateResultValue::ThemeRef(_)
        | EvaluateResultValue::Expr(Expr::ObjectExpression(_) | Expr::ArrayExpression(_))
    )
  {
    arg = match super::super::primitive::primitive(
      &arg,
      stylex_structures::stylex_env::PrimitiveHint::Number,
      traversal_state,
      unary.span,
    ) {
      Ok(value) => value,
      Err(error) => {
        if let Some(refusal) = stylex_js::native::quota_refusal() {
          return deopt(
            &create_unary_expr(&b, unary),
            state,
            &quota_reason(refusal, QuotaBoundary::Growth(NUMERIC_CONVERSION)),
          );
        }
        return super::super::callback_failure::invocation_failure(error, state);
      },
    };
  }
  if matches!(arg, EvaluateResultValue::Host(_)) {
    return match super::super::host_operators::unary_value(op, &arg, traversal_state) {
      Ok(value) => Some(value),
      Err(error) => deopt(&create_unary_expr(&b, unary), state, &error.message),
    };
  }

  if op == UnaryOp::Bang {
    let Some(value) = evaluate_result_to_js_boolean(&arg) else {
      deopt_unsupported!(
        deopt,
        &create_unary_expr(&b, unary),
        state,
        ILLEGAL_PROP_VALUE
      );
    };

    return Some(expr_value(allocator, create_bool_expr(&b, !value)));
  }

  if op == UnaryOp::TypeOf {
    let Some(arg_type) = type_of(&arg) else {
      deopt_unsupported!(
        deopt,
        &create_unary_expr(&b, unary),
        state,
        ILLEGAL_PROP_VALUE
      );
    };

    return Some(expr_value(allocator, create_string_expr(&b, arg_type)));
  }

  match op {
    UnaryOp::Plus => evaluate_unary_numeric_of(unary, &arg, state, traversal_state, fns, |v| v),
    UnaryOp::Minus => evaluate_unary_numeric_of(unary, &arg, state, traversal_state, fns, |v| -v),

    UnaryOp::Tilde => evaluate_unary_numeric_of(unary, &arg, state, traversal_state, fns, |v| {
      f64::from(!coercions::to_int32(v))
    }),
    _ => deopt(
      &create_unary_expr(&b, unary),
      state,
      &unsupported_operator(op.as_str()),
    ),
  }
}

/// The type name `typeof` answers for an evaluated value, or `None` where the value's kind cannot be read.
fn type_of(value: &EvaluateResultValue<'_>) -> Option<&'static str> {
  let EvaluateResultValue::Expr(expr) = value else {
    // Every value the evaluator has of its own stands for an object or a function upstream, and the one `ToObject` bridge decides which.
    return match evaluate_result_to_js_object(value)? {
      coercions::ObjectCoercion::Function => Some("function"),
      _ => Some("object"),
    };
  };

  match expr {
    Expr::StringLiteral(_) => Some("string"),
    Expr::BooleanLiteral(_) => Some("boolean"),
    Expr::NumericLiteral(_) => Some("number"),

    Expr::BigIntLiteral(_) => Some("bigint"),
    Expr::Identifier(ident) if is_js_undefined(ident) => Some("undefined"),
    // It cannot arrive from a fold -- the dispatch refuses every expression kind the table above and the bridge do not cover -- so what it guards is a caller asking about a value the evaluator never made.
    _ => match coercions::to_object(expr)? {
      coercions::ObjectCoercion::Function => Some("function"),
      _ => Some("object"),
    },
  }
}

/// `ToNumber` over an evaluated operand, then the operator's arithmetic.
fn evaluate_unary_numeric_of<'a>(
  unary: &UnaryExpr<'a>,
  arg: &EvaluateResultValue<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
  transform: impl FnOnce(f64) -> f64,
) -> Option<EvaluateResultValue<'a>> {
  let b = state.builder();
  let value = match operand_to_js_number(arg, state, traversal_state, fns) {
    Ok(value) => value,
    Err(refusal) => deopt_unsupported!(
      deopt,
      &create_unary_expr(&b, unary),
      state,
      &refusal.reason(traversal_state.character_ceiling())
    ),
  };

  Some(expr_value(
    state.allocator,
    create_number_expr(&b, transform(value)),
  ))
}

#[cfg(test)]
#[path = "tests/type_of_tests.rs"]
mod type_of_tests;

#[cfg(test)]
#[path = "tests/unary_operator_tests.rs"]
mod unary_operator_tests;
