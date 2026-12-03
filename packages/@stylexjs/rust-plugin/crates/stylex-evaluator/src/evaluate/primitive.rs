use super::*;
use stylex_state::types::EvaluationFailure;
use stylex_structures::stylex_env::{HostKind, HostValue, PrimitiveHint};
fn failure(message: &str, span: Span) -> EvaluationFailure {
  EvaluationFailure {
    message: message.into(),
    span,
    plain: false,
  }
}
fn is_primitive(value: &EvaluateResultValue<'_>) -> bool {
  match value {
    EvaluateResultValue::Expr(
      Expr::StringLiteral(_)
      | Expr::NumericLiteral(_)
      | Expr::BooleanLiteral(_)
      | Expr::NullLiteral(_)
      | Expr::Identifier(_),
    )
    | EvaluateResultValue::Null => true,
    EvaluateResultValue::Host(value) => {
      matches!(&value.value,HostValue::Ref(reference) if matches!(reference.kind,HostKind::Symbol|HostKind::BigInt))
    },
    _ => false,
  }
}
pub(super) fn primitive<'a>(
  value: &EvaluateResultValue<'a>,
  hint: PrimitiveHint,
  state: &mut StateManager<'a>,
  span: Span,
) -> Result<EvaluateResultValue<'a>, EvaluationFailure> {
  let allocator = state.allocator();
  let b = AstBuilder::new(allocator);
  stylex_js::native::charge_work(1)
    .ok_or_else(|| failure("Static evaluation exceeded its resource limit.", span))?;
  if is_primitive(value) {
    return Ok(value.clone());
  }
  if let Some(promoted) = super::heap_values::promoted(value, state) {
    return primitive(&promoted, hint, state, span);
  }
  match value {
    EvaluateResultValue::FunctionConfigMap(_)
    | EvaluateResultValue::EnvObject(_)
    | EvaluateResultValue::Map(_) => Ok(expr_value(
      allocator,
      create_string_expr(&b, "[object Object]"),
    )),
    EvaluateResultValue::ThemeRef(reference) => Ok(expr_value(
      allocator,
      create_string_expr(&b, &reference.to_string_value()),
    )),
    EvaluateResultValue::Object(object) => {
      // A custom prototype chain that is known, reaches Object.prototype and adds no
      // conversion method converts as an ordinary object.
      let ordinary_chain = object.reaches_object_prototype()
        && object.prototype.as_deref().is_some_and(|prototype| {
          prototype.lookup("toString") == Some(None) && prototype.lookup("valueOf") == Some(None)
        });
      if object.custom_prototype && !ordinary_chain {
        return Err(failure(
          "Unsupported custom prototype during static coercion.",
          span,
        ));
      }
      let methods = if hint == PrimitiveHint::String {
        ["toString", "valueOf"]
      } else {
        ["valueOf", "toString"]
      };
      for method in methods {
        match object.entries.get(method) {
          Some(EvaluateResultValue::Callback(function)) => {
            let result = super::function_scope::evaluate_function_in_scope(
              function,
              vec![],
              state,
              span,
              &rustc_hash::FxHashMap::default(),
            )?;
            if is_primitive(&result) {
              return Ok(result);
            }
          },
          Some(_) => {},
          None if method == "toString" && !object.null_prototype => {
            return Ok(expr_value(
              allocator,
              create_string_expr(&b, "[object Object]"),
            ));
          },
          None => {},
        }
      }
      Err(failure("Cannot convert object to primitive value", span))
    },
    EvaluateResultValue::Expr(Expr::ObjectExpression(_)) => {
      primitive(&super::heap_values::share(value.clone()), hint, state, span)
    },
    EvaluateResultValue::Vec(_)
    | EvaluateResultValue::SharedArray(_)
    | EvaluateResultValue::NativeArray(_)
    | EvaluateResultValue::Expr(Expr::ArrayExpression(_)) => Ok(expr_value(
      allocator,
      super::host_values::utf16_expr(&b, &string_units(value, state, span)?),
    )),
    EvaluateResultValue::Host(value) => {
      let HostValue::Ref(reference) = &value.value else {
        return Err(failure("Unsupported host primitive conversion.", span));
      };
      let Some(host) = state
        .host_environment()
        .map(|environment| environment.host.clone())
      else {
        return Err(failure("JavaScript host is not configured.", span));
      };
      stylex_js::native::observe_host_operation();
      let value = host
        .to_primitive(reference, hint)
        .map_err(|error| failure(&error.message, span))?;
      Ok(super::host_dispatch::host_result(allocator, value, None))
    },
    _ => Err(failure(
      "Cannot convert a function to a compile-time primitive.",
      span,
    )),
  }
}
pub(super) fn string_units<'a>(
  value: &EvaluateResultValue<'a>,
  state: &mut StateManager<'a>,
  span: Span,
) -> Result<Vec<u16>, EvaluationFailure> {
  let allocator = state.allocator();
  if let Some(promoted) = super::heap_values::promoted(value, state) {
    return string_units(&promoted, state, span);
  }
  let _depth = if matches!(
    value,
    EvaluateResultValue::Vec(_)
      | EvaluateResultValue::SharedArray(_)
      | EvaluateResultValue::NativeArray(_)
      | EvaluateResultValue::Expr(Expr::ArrayExpression(_))
  ) {
    Some(
      stylex_js::native::enter_value_depth()
        .ok_or_else(|| failure("Static evaluation exceeded its resource limit.", span))?,
    )
  } else {
    None
  };
  match value {
    EvaluateResultValue::Expr(Expr::ArrayExpression(array)) => {
      let mut values = Vec::with_capacity(array.elements.len());
      for element in &array.elements {
        match element {
          ArrayExpressionElement::Elision(_) => values.push(super::js_undefined(allocator)),
          element => match element.as_expression() {
            // An element of a value the evaluator holds is an arena node owned by no tree.
            Some(element) => values.push(EvaluateResultValue::Expr(element)),
            None => {
              return Err(failure(
                "Unsupported unevaluated array spread during coercion.",
                span,
              ));
            },
          },
        }
      }
      return append(values, state, span);
    },
    EvaluateResultValue::Vec(values) => return append(values.clone(), state, span),
    EvaluateResultValue::SharedArray(values) => {
      return append(values.iter().cloned().collect(), state, span);
    },
    EvaluateResultValue::NativeArray(values) => {
      let values = values
        .iter()
        .cloned()
        .map(|value| {
          super::native_call::native_result(value, state)
            .ok_or_else(|| failure("Unsupported array string conversion.", span))
        })
        .collect::<Result<Vec<_>, _>>()?;
      return append(values, state, span);
    },
    _ => {},
  }
  let value = if is_primitive(value) {
    value.clone()
  } else {
    primitive(value, PrimitiveHint::String, state, span)?
  };
  match value {
    EvaluateResultValue::Expr(Expr::StringLiteral(value)) => {
      Ok(value.value.encode_utf16().collect())
    },
    EvaluateResultValue::Expr(Expr::NumericLiteral(value)) => Ok(
      stylex_js::native::number_string(value.value)
        .encode_utf16()
        .collect(),
    ),
    EvaluateResultValue::Expr(Expr::BooleanLiteral(value)) => Ok(
      if value.value { "true" } else { "false" }
        .encode_utf16()
        .collect(),
    ),
    EvaluateResultValue::Expr(Expr::NullLiteral(_)) => Ok("null".encode_utf16().collect()),
    EvaluateResultValue::Expr(Expr::Identifier(id)) => match id.name.as_str() {
      "undefined" => Ok("undefined".encode_utf16().collect()),
      "NaN" => Ok("NaN".encode_utf16().collect()),
      "Infinity" => Ok("Infinity".encode_utf16().collect()),
      _ => Err(failure("Referenced constant is not defined.", span)),
    },
    EvaluateResultValue::Null => Ok("undefined".encode_utf16().collect()),
    EvaluateResultValue::Host(value) => {
      let Some(host) = state
        .host_environment()
        .map(|environment| environment.host.clone())
      else {
        return Err(failure("JavaScript host is not configured.", span));
      };
      stylex_js::native::observe_host_operation();
      let result = host
        .binary("+", &HostValue::String(String::new()), &value.value)
        .map_err(|error| failure(&error.message, span))?;
      match result {
        HostValue::String(text) => Ok(text.encode_utf16().collect()),
        HostValue::Utf16(text) => Ok(text.to_vec()),
        _ => Err(failure("Unsupported implicit string conversion.", span)),
      }
    },
    _ => Err(failure(
      "Cannot convert value to a compile-time string.",
      span,
    )),
  }
}
/// The `,`-joined string units of `values`, as `Array.prototype.join` writes them.
fn append<'a>(
  values: Vec<EvaluateResultValue<'a>>,
  state: &mut StateManager<'a>,
  span: Span,
) -> Result<Vec<u16>, EvaluationFailure> {
  let mut output = vec![];
  for (index, value) in values.into_iter().enumerate() {
    if index > 0 {
      output.push(44);
    }
    if !evaluate_result_is_nullish(&value) {
      output.extend(string_units(&value, state, span)?);
    }
    let limit = stylex_js::native::character_limit();
    if output.len() > limit {
      let _: Option<()> = stylex_js::native::refuse_quota(
        stylex_js::native::QuotaKind::Characters,
        limit,
        output.len(),
      );
      return Err(failure(
        "Static evaluation exceeded its resource limit.",
        span,
      ));
    }
  }
  Ok(output)
}
