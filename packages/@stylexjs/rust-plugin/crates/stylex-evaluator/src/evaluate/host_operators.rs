use super::*;
use stylex_structures::stylex_env::{HostError, HostResult, HostValue};

pub(super) fn binary_values<'a>(
  op: stylex_oxc_ast::ops::BinaryOp,
  left: &EvaluateResultValue<'a>,
  right: &EvaluateResultValue<'a>,
  traversal: &StateManager<'a>,
) -> HostResult<EvaluateResultValue<'a>> {
  let Some(environment) = traversal.host_environment() else {
    return Err(HostError {
      message: "JavaScript host is not configured.".into(),
    });
  };
  let left = super::host_dispatch::argument(left, traversal, environment.host.clone())?;
  let right = super::host_dispatch::argument(right, traversal, environment.host.clone())?;
  stylex_js::native::observe_host_operation();
  Ok(super::host_dispatch::host_result(
    traversal.allocator(),
    environment.host.binary(op.as_str(), &left, &right)?,
    None,
  ))
}
pub(super) fn unary_value<'a>(
  op: stylex_oxc_ast::ops::UnaryOp,
  value: &EvaluateResultValue<'a>,
  traversal: &StateManager<'a>,
) -> HostResult<EvaluateResultValue<'a>> {
  let Some(environment) = traversal.host_environment() else {
    return Err(HostError {
      message: "JavaScript host is not configured.".into(),
    });
  };
  let value = super::host_dispatch::argument(value, traversal, environment.host.clone())?;
  if op == stylex_oxc_ast::ops::UnaryOp::TypeOf
    && let HostValue::Ref(reference) = value
  {
    return Ok(expr_value(
      traversal.allocator(),
      create_string_expr(traversal.builder(), environment.host.type_of(&reference)),
    ));
  }
  stylex_js::native::observe_host_operation();
  Ok(super::host_dispatch::host_result(
    traversal.allocator(),
    environment.host.unary(op.as_str(), &value)?,
    None,
  ))
}
