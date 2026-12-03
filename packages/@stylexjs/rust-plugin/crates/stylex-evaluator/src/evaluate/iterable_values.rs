use super::*;
use stylex_structures::stylex_env::{HostError, HostResult, HostValue};
/// Expand one already-evaluated value by JavaScript iteration.
pub(super) fn iterable_values<'a>(
  value: &EvaluateResultValue<'a>,
  state: &StateManager<'a>,
) -> HostResult<Option<Vec<EvaluateResultValue<'a>>>> {
  let allocator = state.allocator();
  let promoted = super::heap_values::promoted(value, state);
  let value = promoted.as_ref().unwrap_or(value);
  let values = match value {
    EvaluateResultValue::Vec(values) => values.clone(),
    EvaluateResultValue::SharedArray(values) => values.iter().cloned().collect(),
    EvaluateResultValue::NativeArray(values) => values
      .iter()
      .cloned()
      .map(|value| {
        super::native_call::native_result(
          if matches!(value, stylex_js::native::Value::Hole) {
            stylex_js::native::Value::Undefined
          } else {
            value
          },
          state,
        )
      })
      .collect::<Option<Vec<_>>>()
      .ok_or_else(|| HostError {
        message: "Unsupported array element during iteration.".into(),
      })?,
    EvaluateResultValue::Host(value) => {
      let HostValue::Ref(reference) = &value.value else {
        return Ok(None);
      };
      let Some(environment) = state.host_environment() else {
        return Err(HostError {
          message: "JavaScript host is not configured.".into(),
        });
      };
      stylex_js::native::observe_host_operation();
      environment
        .host
        .iterate(reference)?
        .into_iter()
        .map(|value| super::host_dispatch::host_result(allocator, value, None))
        .collect()
    },
    EvaluateResultValue::Expr(Expr::ArrayExpression(values)) => {
      let mut result = Vec::with_capacity(values.elements.len());
      for element in &values.elements {
        match element {
          ArrayExpressionElement::Elision(_) => result.push(super::js_undefined(allocator)),
          ArrayExpressionElement::SpreadElement(_) => return Ok(None),
          element => match element.as_expression() {
            // An element of a value the evaluator holds is an arena node owned by no tree.
            Some(element) => result.push(EvaluateResultValue::Expr(element)),
            None => return Ok(None),
          },
        }
      }
      result
    },
    EvaluateResultValue::Expr(Expr::StringLiteral(text)) => {
      let units = text.value.encode_utf16().collect::<Vec<u16>>();
      let mut result = vec![];
      let mut index = 0;
      while index < units.len() {
        let width = if (0xD800..=0xDBFF).contains(&units[index])
          && units
            .get(index + 1)
            .is_some_and(|unit| (0xDC00..=0xDFFF).contains(unit))
        {
          2
        } else {
          1
        };
        result.push(expr_value(
          allocator,
          super::host_values::utf16_expr(&AstBuilder::new(allocator), &units[index..index + width]),
        ));
        index += width;
      }
      result
    },
    _ => return Ok(None),
  };
  stylex_js::native::charge_work(values.len())
    .and_then(|_| stylex_js::native::charge_output(values.len()))
    .ok_or_else(|| HostError {
      message: "Static evaluation exceeded its resource limit.".into(),
    })?;
  Ok(Some(values))
}
