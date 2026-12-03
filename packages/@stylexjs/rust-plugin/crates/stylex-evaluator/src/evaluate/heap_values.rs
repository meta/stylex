use super::*;
use stylex_state::evaluate_result_value::{EvaluatedObject, HostedValue};
use stylex_state::state_manager::evaluation_scope::HeapRc;
use stylex_structures::stylex_env::{Adoptable, HostError, HostRef, HostResult, HostValue};
/// Stable native allocations stay native until the first host crossing.
/// The elements and properties of a value the evaluator holds are arena nodes owned by no
/// tree, so the shared form reads them in place instead of copying them.
pub(super) fn share(value: EvaluateResultValue<'_>) -> EvaluateResultValue<'_> {
  match value {
    EvaluateResultValue::Vec(values) => EvaluateResultValue::SharedArray(Rc::new(values)),
    EvaluateResultValue::Expr(Expr::ArrayExpression(array))
      if array
        .elements
        .iter()
        .all(|element| element.as_expression().is_some()) =>
    {
      EvaluateResultValue::SharedArray(Rc::new(
        array
          .elements
          .iter()
          .filter_map(ArrayExpressionElement::as_expression)
          .map(|element| share(EvaluateResultValue::Expr(element)))
          .collect(),
      ))
    },
    EvaluateResultValue::Expr(Expr::ObjectExpression(object)) => {
      let mut entries = IndexMap::default();
      for prop in &object.properties {
        if let Some(kv) = as_key_value(prop) {
          entries.insert(
            key_value_name(kv).into_owned(),
            share(EvaluateResultValue::Expr(&kv.value)),
          );
        }
      }
      EvaluateResultValue::Object(Rc::new(EvaluatedObject {
        entries,
        null_prototype: false,
        custom_prototype: false,
        prototype: None,
        builtin_prototype: false,
      }))
    },
    value => value,
  }
}
fn allocation<'a>(value: &EvaluateResultValue<'a>) -> Option<(u8, HeapRc<'a>)> {
  match value {
    EvaluateResultValue::Object(v) => Some((0, v.clone())),
    EvaluateResultValue::SharedArray(v) => Some((1, v.clone())),
    EvaluateResultValue::NativeArray(v) => Some((2, v.clone())),
    _ => None,
  }
}
pub(super) fn promoted<'a>(
  value: &EvaluateResultValue<'a>,
  state: &StateManager<'a>,
) -> Option<EvaluateResultValue<'a>> {
  let environment = state.host_environment()?;
  let (kind, allocation) = allocation(value)?;
  let heap = state.evaluation_heap();
  let reference = heap
    .as_ref()
    .borrow()
    .reference(environment.host.owner(), kind, &allocation)?;
  Some(EvaluateResultValue::Host(HostedValue {
    value: HostValue::Ref(reference),
    receiver: HostValue::Undefined,
  }))
}
pub(super) fn adopt<'a>(
  value: &EvaluateResultValue<'a>,
  state: &StateManager<'a>,
) -> HostResult<Option<HostRef>> {
  let Some(environment) = state.host_environment() else {
    return Ok(None);
  };
  let Some((kind, allocation)) = allocation(value) else {
    return Ok(None);
  };
  let heap = state.evaluation_heap();
  let owner = environment.host.owner();
  if let Some(reference) = heap.as_ref().borrow().reference(owner, kind, &allocation) {
    return Ok(Some(reference));
  }
  let host = environment.host.clone();
  let data = match value {
    EvaluateResultValue::Object(object) if object.custom_prototype => {
      return Err(HostError {
        message: "A custom-prototype source object cannot cross the static host boundary.".into(),
      });
    },
    EvaluateResultValue::Object(object) => Adoptable::Object {
      null_prototype: object.null_prototype,
      entries: object
        .entries
        .iter()
        .map(|(key, value)| {
          Ok((
            key.clone(),
            super::host_dispatch::argument(value, state, host.clone())?,
          ))
        })
        .collect::<HostResult<_>>()?,
    },
    EvaluateResultValue::SharedArray(values) => Adoptable::Array(
      values
        .iter()
        .map(|value| super::host_dispatch::argument(value, state, host.clone()).map(Some))
        .collect::<HostResult<_>>()?,
    ),
    EvaluateResultValue::NativeArray(values) => Adoptable::Array(
      values
        .iter()
        .cloned()
        .map(|value| {
          if matches!(value, stylex_js::native::Value::Hole) {
            return Ok(None);
          }
          let value = super::native_call::native_result(value, state).ok_or_else(|| HostError {
            message: "Unsupported native array element.".into(),
          })?;
          super::host_dispatch::argument(&value, state, host.clone()).map(Some)
        })
        .collect::<HostResult<_>>()?,
    ),
    _ => return Ok(None),
  };
  stylex_js::native::observe_host_operation();
  let reference = host.adopt(data)?;
  heap
    .borrow_mut()
    .record(owner, kind, &allocation, reference.clone());
  Ok(Some(reference))
}
