//! Fallible conversion between host values and evaluator data.
use super::*;
use stylex_ast::ast::convertors::{create_ident_expr, create_null_expr};
use stylex_ast::ast::factories::create_str_key_value_prop;
use stylex_oxc_ast::{ast::StringLiteral, str::JSStrBuilder};
use stylex_structures::stylex_env::{HostEnv, HostError, HostResult, HostValue, Materialized};

/// A string literal holding `units`, lone surrogates included.
pub fn utf16_expr<'a>(b: &AstBuilder<'a>, units: &[u16]) -> Expr<'a> {
  let mut encoded = JSStrBuilder::with_capacity_in(units.len(), b);
  encoded.push_utf16(units);
  Expr::StringLiteral(arena_box(
    b,
    StringLiteral::new(stylex_oxc_ast::DUMMY_SP, encoded.into_js_str(), None, b),
  ))
}
pub fn host_primitive_expr<'a>(b: &AstBuilder<'a>, value: &HostValue) -> Option<Expr<'a>> {
  Some(match value {
    HostValue::Undefined => create_ident_expr(b, "undefined"),
    HostValue::Null => create_null_expr(b),
    HostValue::Bool(value) => create_bool_expr(b, *value),
    HostValue::Number(value) => create_number_expr(b, *value),
    HostValue::String(value) => create_string_expr(b, value),
    HostValue::Utf16(units) => utf16_expr(b, units),
    _ => return None,
  })
}
pub fn materialize_result<'a>(
  value: &EvaluateResultValue<'a>,
  traversal: &StateManager<'a>,
) -> HostResult<Option<Expr<'a>>> {
  let b = AstBuilder::new(traversal.allocator());
  match value {
    EvaluateResultValue::Host(value) => {
      let Some(environment) = traversal.host_environment() else {
        return Err(HostError {
          message: "JavaScript host is not configured.".into(),
        });
      };
      materialize(
        &b,
        &value.value,
        environment.host.as_ref(),
        0,
        &mut rustc_hash::FxHashSet::default(),
      )
    },
    EvaluateResultValue::SharedArray(values) => {
      let mut elems = Vec::new();
      for value in values.iter() {
        let Some(expr) = materialize_result(value, traversal)? else {
          return Ok(None);
        };
        elems.push(create_array_element(expr));
      }
      Ok(Some(create_array_expression(&b, elems)))
    },
    EvaluateResultValue::NativeArray(values) => {
      Ok(super::native_call::native_array_expr(&b, values))
    },
    EvaluateResultValue::Object(value) => {
      let mut props = Vec::new();
      for (key, value) in &value.entries {
        if matches!(value, EvaluateResultValue::Callback(_)) {
          return Ok(None);
        }
        let Some(value) = materialize_result(value, traversal)? else {
          return Ok(None);
        };
        props.push(create_ident_key_value_prop(&b, key, value));
      }
      Ok(Some(create_object_expression(&b, props)))
    },
    EvaluateResultValue::Vec(values) => {
      let mut elems = Vec::with_capacity(values.len());
      for value in values {
        if matches!(value, EvaluateResultValue::Null) {
          elems.push(create_array_element(super::undefined_expr(&b)));
          continue;
        }
        let Some(expr) = materialize_result(value, traversal)? else {
          return Ok(None);
        };
        elems.push(create_array_element(expr));
      }
      Ok(Some(create_array_expression(&b, elems)))
    },
    _ => Ok(evaluate_result_as_expr(&b, value)),
  }
}
fn materialize<'a>(
  b: &AstBuilder<'a>,
  value: &HostValue,
  host: &dyn HostEnv,
  depth: usize,
  path: &mut rustc_hash::FxHashSet<(u64, Rc<str>)>,
) -> HostResult<Option<Expr<'a>>> {
  if depth >= stylex_js::native::MAX_DEPTH || stylex_js::native::charge_work(1).is_none() {
    return Err(HostError {
      message: "Static evaluation exceeded its resource limit.".into(),
    });
  }
  if let Some(expr) = host_primitive_expr(b, value) {
    return Ok(Some(expr));
  }
  let data = match value {
    HostValue::Ref(reference) => {
      let key = (reference.owner, reference.id.clone());
      if !path.insert(key.clone()) {
        return Err(HostError {
          message: "Cyclic compile-time data cannot be materialized.".into(),
        });
      }
      let data = host.materialize(reference)?;
      let result = match data {
        Some(Materialized::Array(items)) => {
          materialize(b, &HostValue::Array(items), host, depth + 1, path)
        },
        Some(Materialized::Object { entries, .. }) => {
          materialize(b, &HostValue::Object(entries), host, depth + 1, path)
        },
        None => Ok(None),
      };
      path.remove(&key);
      return result;
    },
    HostValue::Array(values) => {
      let mut elems = Vec::with_capacity(values.len());
      for value in values {
        let Some(expr) = materialize(b, value, host, depth + 1, path)? else {
          return Ok(None);
        };
        elems.push(create_array_element(expr));
      }
      Some(create_array_expression(b, elems))
    },
    HostValue::Object(values) => {
      let mut props = Vec::with_capacity(values.len());
      for (key, value) in values {
        let Some(expr) = materialize(b, value, host, depth + 1, path)? else {
          return Ok(None);
        };
        props.push(create_str_key_value_prop(b, key, expr));
      }
      Some(create_object_expression(b, props))
    },
    _ => None,
  };
  Ok(data)
}
