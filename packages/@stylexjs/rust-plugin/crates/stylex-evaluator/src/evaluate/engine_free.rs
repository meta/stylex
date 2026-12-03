//! Non-engine entrypoint.
use super::*;
use std::borrow::Cow;
pub(super) type Refusal = Cow<'static, str>;
pub fn prints_a_check(_expr: &Expr<'_>) -> bool {
  false
}
pub(super) fn try_fold<'a>(
  call: &CallExpr<'a>,
  state: &mut EvaluationState<'a>,
  traversal: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> Option<Result<EvaluateResultValue<'a>, String>> {
  super::native_call::fold(call, state, traversal, fns)
}
pub(super) fn unshadowed_applied_global<'e>(
  expr: &Expr<'e>,
  state: &StateManager<'e>,
) -> Option<&'e str> {
  let Expr::Identifier(id) = normalize_expr(expr) else {
    return None;
  };
  if state.declares_binding(&**id) {
    return None;
  }
  if matches!(id.name.as_str(), "String" | "Number" | "Array" | "Object") {
    Some(id.name.as_str())
  } else {
    None
  }
}
pub(super) fn refusal_for_a_property_name(name: &str) -> Option<Refusal> {
  if matches!(name, "constructor" | "__proto__" | "prototype") {
    Some(stylex_constants::constants::evaluation_errors::BLOCKED_PROPERTY_ACCESS.into())
  } else {
    None
  }
}
pub(super) fn refusal_for_a_property_read(prop: &MemberProp<'_, '_>) -> Option<Refusal> {
  match prop {
    MemberProp::Ident(id) => refusal_for_a_property_name(id.name.as_str()),
    MemberProp::Computed(key) => {
      if let Expr::StringLiteral(value) = key {
        value.value.as_str().and_then(refusal_for_a_property_name)
      } else {
        None
      }
    },
    _ => None,
  }
}
