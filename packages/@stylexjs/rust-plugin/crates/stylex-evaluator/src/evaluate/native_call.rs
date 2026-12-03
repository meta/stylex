use super::*;
use stylex_ast::ast::convertors::{create_ident_expr, create_null_expr};
use stylex_ast::ast::factories::create_str_key_value_prop;
use stylex_js::native::{self, Value};
use stylex_oxc_ast::ops::{BinaryOp, UnaryOp};
use stylex_state::state_manager::evaluation_scope::KeptValue;
use stylex_state::types::EvaluationFailure;

struct Bridge<'s, 'a> {
  failure: Option<EvaluationFailure>,
  traversal: &'s mut StateManager<'a>,
}

/// A theme group carried through the native engine as an opaque object.
mod carried_group {
  use std::{cell::Cell, rc::Rc};
  use stylex_oxc_ast::{Ctxt, OwnedId};
  use stylex_state::theme_ref::ThemeRef;
  const TAG: u64 = 1 << 63;
  thread_local! {
    static NEXT: Cell<u64> = const { Cell::new(0) };
  }
  /// The per-evaluation key for one carried group: a name no source text can spell (it holds a NUL), so it can never meet a binding the module wrote.
  fn key(id: u64) -> OwnedId {
    (
      format!("\u{0}stylex-carried-group:{id}").into(),
      Ctxt::EMPTY,
    )
  }
  pub(super) fn carry(group: &ThemeRef) -> Option<u64> {
    if !stylex_js::native::has_active_evaluation() {
      return None;
    }
    let id = NEXT.with(|next| {
      let id = next.get();
      next.set(id.wrapping_add(1));
      (id & !TAG) | TAG
    });
    stylex_js::native::remember_binding(key(id), Rc::new(group.clone()));
    Some(id)
  }
  pub(super) fn resolve(id: u64) -> Option<ThemeRef> {
    if id & TAG == 0 {
      return None;
    }
    stylex_js::native::binding_value::<ThemeRef>(&key(id)).map(|group| (*group).clone())
  }
}

/// The callback a native function value names. The engine's values are `'static`, so a
/// function holds a token the evaluation heap resolves.
fn kept_callback<'a>(
  function: &native::FunctionRef,
  traversal: &StateManager<'a>,
) -> Option<stylex_state::types::EvaluationCallback<'a>> {
  let token = function.value.clone().downcast::<KeptValue>().ok()?;
  match traversal.kept_evaluated_value(&token)? {
    EvaluateResultValue::Callback(callback) => Some(callback),
    _ => None,
  }
}

impl native::Callbacks for Bridge<'_, '_> {
  fn call(&mut self, function: &native::FunctionRef, args: Vec<Value>) -> Option<Value> {
    let callback = kept_callback(function, self.traversal)?;
    let args = args
      .into_iter()
      .map(|v| self.out(v))
      .collect::<Option<Vec<_>>>()?;
    let result = match callback(args, self.traversal) {
      Ok(value) => value,
      Err(error) => {
        if error.plain && !super::callback_failure::in_causal_invocation() {
          stylex_macros::stylex_error::mark_panic_plain();
          stylex_macros::stylex_panic!("{}", error.message);
        }
        self.failure = Some(error);
        return None;
      },
    };
    self.input(&result)
  }
}
impl<'a> Bridge<'_, 'a> {
  fn input(&mut self, result: &EvaluateResultValue<'a>) -> Option<Value> {
    Some(match result {
      EvaluateResultValue::NativeArray(values) => Value::Array(values.clone()),
      EvaluateResultValue::SharedArray(values) => Value::Array(Rc::new(
        values
          .iter()
          .map(|value| self.input(value))
          .collect::<Option<_>>()?,
      )),
      EvaluateResultValue::Object(object) => {
        if object.custom_prototype {
          return None;
        }
        let entries = Rc::new(
          object
            .entries
            .iter()
            .map(|(key, value)| Some((key.clone(), self.input(value)?)))
            .collect::<Option<_>>()?,
        );
        if object.null_prototype {
          Value::NullObject(entries)
        } else {
          Value::Object(entries)
        }
      },
      EvaluateResultValue::Null => Value::Undefined,
      EvaluateResultValue::Expr(expr) => return self.expression(expr),
      EvaluateResultValue::Vec(values) => Value::Array(Rc::new(
        values
          .iter()
          .map(|v| self.input(v))
          .collect::<Option<_>>()?,
      )),
      EvaluateResultValue::Callback(callback) => Value::Function(native::FunctionRef {
        identity: Rc::as_ptr(callback) as usize,
        value: self
          .traversal
          .keep_evaluated_value(EvaluateResultValue::Callback(callback.clone())),
      }),
      EvaluateResultValue::ThemeRef(group) => Value::OpaqueObject(carried_group::carry(group)?),
      _ => return None,
    })
  }
  fn expression(&mut self, expr: &Expr<'a>) -> Option<Value> {
    Some(match normalize_expr(expr) {
      Expr::StringLiteral(s) => native::string_units(s.value.encode_utf16().collect()),
      Expr::NumericLiteral(n) => Value::Number(n.value),
      Expr::BooleanLiteral(b) => Value::Bool(b.value),
      Expr::NullLiteral(_) => Value::Null,
      Expr::Identifier(id) => match id.name.as_str() {
        "undefined" => Value::Undefined,
        "NaN" => Value::Number(f64::NAN),
        "Infinity" => Value::Number(f64::INFINITY),
        _ => return None,
      },
      Expr::UnaryExpression(u) => {
        let v = self.expression(&u.argument)?;
        match UnaryOp::from(u.operator) {
          UnaryOp::Minus => Value::Number(-v.to_number()?),
          UnaryOp::Plus => Value::Number(v.to_number()?),
          UnaryOp::Void => Value::Undefined,
          _ => return None,
        }
      },
      Expr::ArrayExpression(a) => Value::Array(Rc::new(
        a.elements
          .iter()
          .map(|e| match e {
            ArrayExpressionElement::Elision(_) | ArrayExpressionElement::SpreadElement(_) => None,
            e => self.expression(e.as_expression()?),
          })
          .collect::<Option<_>>()?,
      )),
      Expr::ObjectExpression(o) => {
        let mut values = IndexMap::default();
        for p in &o.properties {
          let PropOrSpread::ObjectProperty(p) = p else {
            return None;
          };
          let Prop::KeyValue(kv) = prop_of(p) else {
            return None;
          };
          let key = match prop_name(kv) {
            PropName::Ident(i) => i.name.to_string(),
            PropName::Str(s) => s.value.as_str()?.to_owned(),
            PropName::Num(n) => native::number_string(n.value),
            _ => return None,
          };
          values.insert(key, self.expression(&kv.value)?);
        }
        Value::Object(Rc::new(values))
      },
      _ => return None,
    })
  }
  fn out(&self, value: Value) -> Option<EvaluateResultValue<'a>> {
    native_result(value, self.traversal)
  }
}

/// A native value written as an expression.
fn expression_out<'a>(b: &AstBuilder<'a>, value: Value) -> Option<Expr<'a>> {
  Some(match value {
    Value::Undefined | Value::Hole => create_ident_expr(b, "undefined"),
    Value::Null => create_null_expr(b),
    Value::Bool(value) => create_bool_expr(b, value),

    Value::Number(value) => stylex_js::coercions::js_number_expr(b, value),
    Value::String(value) => create_string_expr(b, &value),
    Value::Utf16(units) => super::host_values::utf16_expr(b, &units),
    Value::Array(values) => {
      let values = values
        .iter()
        .cloned()
        .map(|v| {
          if matches!(v, Value::Hole) {
            Some(stylex_ast::ast::factories::create_array_hole(b))
          } else {
            Some(create_array_element(expression_out(b, v)?))
          }
        })
        .collect::<Option<_>>()?;
      create_array_expression(b, values)
    },
    Value::Object(values) | Value::NullObject(values) => {
      let props = values
        .iter()
        .map(|(key, v)| {
          Some(create_str_key_value_prop(
            b,
            key,
            expression_out(b, v.clone())?,
          ))
        })
        .collect::<Option<_>>()?;
      create_object_expression(b, props)
    },
    _ => return None,
  })
}

pub(super) fn fold<'a>(
  call: &CallExpr<'a>,
  state: &mut EvaluationState<'a>,
  traversal: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> Option<Result<EvaluateResultValue<'a>, String>> {
  let allocator = traversal.allocator();
  let b = AstBuilder::new(allocator);
  let callee = normalize_expr(&call.callee);
  if let Expr::Identifier(ident) = callee
    && ident.name == "Math"
    && !traversal.declares_binding(&**ident)
  {
    return Some(Err(
      stylex_constants::constants::evaluation_errors::not_a_function("Math"),
    ));
  }
  // The reference implementation labels this call and never resolves the receiver, so the refusal is the call's own `Unsupported expression: CallExpression` at the call's frame.
  if let Some(member) = as_plain_member(callee)
    && is_a_mutating_array_method(member_prop(member))
    && let Expr::Identifier(ident) = normalize_expr(member.object())
    && names_a_written_array(ident, traversal)
  {
    evaluate_func_call_args(call, state, traversal, fns)?;

    return Some(Err(unsupported_expression("CallExpression")));
  }
  let (namespace, method, receiver) = match callee {
    Expr::Identifier(id)
      if !traversal.declares_binding(&**id)
        && matches!(id.name.as_str(), "String" | "Number" | "Array" | "Object") =>
    {
      (None, id.name.to_string(), None)
    },
    callee if as_plain_member(callee).is_some() => {
      let member = as_plain_member(callee)?;
      let key = match member_prop(member) {
        MemberProp::Ident(key) => key.name.to_string(),
        MemberProp::Computed(key) => {
          if let Expr::StringLiteral(s) = key {
            s.value.as_str()?.to_owned()
          } else if let Expr::NumericLiteral(n) = key {
            native::number_string(n.value)
          } else {
            return None;
          }
        },
        _ => return None,
      };
      if key == "constructor" {
        return Some(Err(
          stylex_constants::constants::evaluation_errors::escaping_property(&key),
        ));
      }
      if let Expr::Identifier(id) = normalize_expr(member.object()) {
        if !traversal.declares_binding(&**id)
          && matches!(
            id.name.as_str(),
            "Math" | "Number" | "String" | "Object" | "Array"
          )
        {
          (Some(id.name.to_string()), key, None)
        } else {
          if state
            .functions
            .member_expressions
            .contains_key(&ImportSources::Regular(id.name.to_string()))
          {
            return None;
          }
          let value = match evaluate_cached(member.object(), state, traversal, fns) {
            Some(value) => value,
            None => {
              return Some(Err(
                state
                  .deopt_reason
                  .clone()
                  .unwrap_or_else(|| "Unsupported expression: MemberExpression".into()),
              ));
            },
          };
          (None, key, Some(value))
        }
      } else {
        let value = match evaluate_cached(member.object(), state, traversal, fns) {
          Some(value) => value,
          None => {
            return Some(Err(
              state
                .deopt_reason
                .clone()
                .unwrap_or_else(|| "Unsupported expression: MemberExpression".into()),
            ));
          },
        };
        (None, key, Some(value))
      }
    },
    _ => return None,
  };
  if let Some(namespace) = namespace.as_deref()
    && !native::supports_static(namespace, &method)
  {
    return Some(Err(unsupported_expression("CallExpression")));
  }

  if matches!(receiver, Some(EvaluateResultValue::FunctionConfig(_))) {
    return None;
  }

  let mut not_callable = false;
  if let Some(receiver) = receiver.as_ref()
    && !matches!(
      receiver,
      EvaluateResultValue::Host(_)
        | EvaluateResultValue::EnvObject(_)
        | EvaluateResultValue::FunctionConfig(_)
        | EvaluateResultValue::FunctionConfigMap(_)
        | EvaluateResultValue::ThemeRef(_)
    )
  {
    let read_fails = evaluate_result_is_nullish(receiver);
    let own = match receiver {
      EvaluateResultValue::Object(object) => object.entries.get(&method).cloned(),
      EvaluateResultValue::SharedArray(values) => method
        .parse::<usize>()
        .ok()
        .and_then(|index| values.get(index))
        .cloned(),
      EvaluateResultValue::NativeArray(values) => method
        .parse::<usize>()
        .ok()
        .and_then(|index| values.get(index))
        .cloned()
        .and_then(|value| native_result(value, traversal)),
      _ => None,
    };
    if own.as_ref().is_some_and(|value| {
      !matches!(
        value,
        EvaluateResultValue::Callback(_) | EvaluateResultValue::Host(_)
      )
    }) {
      not_callable = true;
    }
    if own.is_none() {
      let mut bridge = Bridge {
        failure: None,
        traversal,
      };
      if let Some(value) = bridge.input(receiver)
        && !native::supports_method(&value, &method)
      {
        not_callable = true;
      }
    }
    if not_callable && read_fails {
      return Some(Err(unsupported_expression("CallExpression")));
    }
  }
  let mut args = evaluate_func_call_args(call, state, traversal, fns)?;
  if not_callable {
    return Some(Err(unsupported_expression("CallExpression")));
  }

  if namespace.as_deref() == Some("Object") {
    for value in &mut args {
      if let Some(registered) = super::builtin_value::registered_callback(value, traversal) {
        *value = registered;
      }
    }
  }

  if namespace.as_deref() == Some("Object")
    && matches!(
      method.as_str(),
      "keys" | "values" | "entries" | "getOwnPropertyNames" | "getOwnPropertySymbols" | "hasOwn"
    )
    && args.first().is_none_or(evaluate_result_is_nullish)
  {
    return Some(Err(NULLISH_TO_OBJECT.into()));
  }
  if namespace.as_deref() == Some("Math") {
    for value in &mut args {
      if matches!(
        value,
        EvaluateResultValue::Object(_)
          | EvaluateResultValue::SharedArray(_)
          | EvaluateResultValue::NativeArray(_)
          | EvaluateResultValue::Vec(_)
          | EvaluateResultValue::ThemeRef(_)
          | EvaluateResultValue::Expr(Expr::ObjectExpression(_) | Expr::ArrayExpression(_))
      ) {
        *value = match super::primitive::primitive(
          value,
          stylex_structures::stylex_env::PrimitiveHint::Number,
          traversal,
          call.span,
        ) {
          Ok(value) => value,
          Err(error) => {
            super::callback_failure::invocation_failure(error, state);
            return None;
          },
        };
      }
      if let EvaluateResultValue::Host(hosted) = value {
        let Some(host) = traversal
          .host_environment()
          .map(|environment| environment.host.clone())
        else {
          return Some(Err("JavaScript host is not configured.".into()));
        };
        native::observe_host_operation();
        *value = match host.unary("+", &hosted.value) {
          Ok(value) => super::host_dispatch::host_result(allocator, value, None),
          Err(error) => return Some(Err(error.message)),
        };
      }
    }
  }
  if namespace.is_none()
    && receiver.is_none()
    && method == "Object"
    && let Some(value) = args.first()
    && matches!(
      value,
      EvaluateResultValue::Object(_)
        | EvaluateResultValue::SharedArray(_)
        | EvaluateResultValue::NativeArray(_)
        | EvaluateResultValue::Vec(_)
        | EvaluateResultValue::ThemeRef(_)
        | EvaluateResultValue::Callback(_)
        | EvaluateResultValue::Host(_)
    )
  {
    return Some(Ok(value.clone()));
  }
  if namespace.is_none()
    && receiver.is_none()
    && matches!(method.as_str(), "String" | "Number")
    && let Some(value) = args.first()
    && matches!(
      value,
      EvaluateResultValue::Object(_)
        | EvaluateResultValue::SharedArray(_)
        | EvaluateResultValue::NativeArray(_)
        | EvaluateResultValue::Vec(_)
        | EvaluateResultValue::ThemeRef(_)
        | EvaluateResultValue::Expr(Expr::ObjectExpression(_) | Expr::ArrayExpression(_))
    )
  {
    let hint = if method == "String" {
      stylex_structures::stylex_env::PrimitiveHint::String
    } else {
      stylex_structures::stylex_env::PrimitiveHint::Number
    };
    args[0] = match super::primitive::primitive(value, hint, traversal, call.span) {
      Ok(value) => value,
      Err(error) => {
        if let Some(refusal) = native::quota_refusal() {
          let kind = if method == "String" {
            stylex_constants::constants::evaluation_errors::STRING_CONVERSION
          } else {
            NUMERIC_CONVERSION
          };
          return Some(Err(quota_reason(refusal, QuotaBoundary::Growth(kind))));
        }
        super::callback_failure::invocation_failure(error, state);
        return None;
      },
    };
  }

  if namespace.as_deref() == Some("Object")
    && method == "is"
    && args.len() >= 2
    && let Some(equal) = shared_identity(&args[0], &args[1])
  {
    return Some(Ok(expr_value(allocator, create_bool_expr(&b, equal))));
  }
  // Own-property questions on an object whose known prototype chain reaches
  // Object.prototype without redefining the method: the bridge cannot carry a
  // custom prototype, and the answer reads only the object's own entries.
  let own_question = match (namespace.as_deref(), receiver.as_ref()) {
    // Not when the object has its own entry under the method's name: that is called.
    (None, Some(EvaluateResultValue::Object(object)))
      if matches!(method.as_str(), "hasOwnProperty" | "propertyIsEnumerable")
        && !object.entries.contains_key(&method) =>
    {
      Some((object, args.first()))
    },
    (Some("Object"), _) if method == "hasOwn" => match args.first() {
      Some(EvaluateResultValue::Object(object)) => Some((object, args.get(1))),
      _ => None,
    },
    _ => None,
  };
  if let Some((object, key)) = own_question
    && object.custom_prototype
    && (namespace.is_some() && object.reaches_object_prototype()
      || object.inherits_object_method(&method))
    && let Some(key) = key.and_then(own_key_name)
  {
    let own = object.entries.contains_key(&key);
    return Some(Ok(expr_value(allocator, create_bool_expr(&b, own))));
  }
  if args
    .iter()
    .any(|value| matches!(value, EvaluateResultValue::Host(_)))
  {
    let Some(environment) = traversal.host_environment() else {
      return Some(Err("JavaScript host is not configured.".into()));
    };
    let host = environment.host.clone();
    let structural = namespace.as_deref().is_some_and(|ns| match ns {
      "Object" => matches!(
        method.as_str(),
        "keys"
          | "values"
          | "entries"
          | "hasOwn"
          | "getOwnPropertyNames"
          | "getOwnPropertySymbols"
          | "fromEntries"
          | "groupBy"
          | "is"
          | "isFrozen"
          | "isSealed"
          | "isExtensible"
      ),
      "Array" => matches!(method.as_str(), "from" | "of" | "isArray"),
      "String" => method == "raw",
      _ => false,
    });
    if structural {
      let values = match args
        .iter()
        .map(|value| super::host_dispatch::argument(value, traversal, host.clone()))
        .collect::<Result<Vec<_>, _>>()
      {
        Ok(values) => values,
        Err(error) => return Some(Err(error.message)),
      };
      native::observe_host_operation();
      if namespace.as_deref() == Some("Array") && method == "isArray" {
        let value = match values.first() {
          Some(stylex_structures::stylex_env::HostValue::Ref(reference)) => {
            host.is_array(reference)
          },
          _ => Ok(false),
        };
        return Some(
          value
            .map(|value| expr_value(allocator, create_bool_expr(&b, value)))
            .map_err(|error| error.message),
        );
      }
      return Some(
        host
          .static_builtin(namespace.as_deref().unwrap_or(""), &method, &values)
          .map(|value| super::host_dispatch::host_result(allocator, value, None))
          .map_err(|error| error.message),
      );
    }
    if namespace.is_none() && receiver.is_none() && matches!(method.as_str(), "String" | "Number") {
      let value = match super::host_dispatch::argument(&args[0], traversal, host.clone()) {
        Ok(value) => value,
        Err(error) => return Some(Err(error.message)),
      };
      native::observe_host_operation();
      let result = if method == "String" {
        host.to_string(&value)
      } else {
        host.to_number(&value)
      };
      return Some(
        result
          .map(|value| super::host_dispatch::host_result(allocator, value, None))
          .map_err(|error| error.message),
      );
    }
  }
  let receiver =
    receiver.map(|value| super::heap_values::promoted(&value, traversal).unwrap_or(value));

  let own = match receiver.as_ref() {
    Some(EvaluateResultValue::NativeArray(values)) => method
      .parse::<usize>()
      .ok()
      .filter(|index| index.to_string() == method)
      .and_then(|index| values.get(index).cloned())
      .and_then(|value| native_result(value, traversal)),
    Some(EvaluateResultValue::SharedArray(values)) => method
      .parse::<usize>()
      .ok()
      .filter(|index| index.to_string() == method)
      .and_then(|index| values.get(index).cloned()),
    Some(EvaluateResultValue::Vec(values)) => method
      .parse::<usize>()
      .ok()
      .filter(|index| index.to_string() == method)
      .and_then(|index| values.get(index).cloned()),
    Some(EvaluateResultValue::Object(object)) => object.entries.get(&method).cloned(),
    _ => None,
  };
  if let Some(EvaluateResultValue::Callback(function)) = own {
    return Some(
      super::function_scope::evaluate_function_in_scope(
        &function,
        args,
        traversal,
        call.span,
        &rustc_hash::FxHashMap::default(),
      )
      .map_err(|error| error.message),
    );
  }
  if let Some(EvaluateResultValue::Host(value)) = &receiver {
    let function = match super::host_dispatch::get(value, &method, traversal) {
      Ok(value) => value,
      Err(error) => return Some(Err(error.message)),
    };
    let EvaluateResultValue::Host(function) = function else {
      return Some(Err(NON_CONSTANT.into()));
    };
    return Some(
      super::host_dispatch::call(&function, &args, traversal).map_err(|error| error.message),
    );
  }
  let mut bridge = Bridge {
    failure: None,
    traversal,
  };
  let bound_receiver_name =
    match as_plain_member(callee).map(|member| normalize_expr(member.object())) {
      Some(Expr::Identifier(ident)) if bridge.traversal.declaration_of(&**ident).is_some() => {
        Some(ident.name.to_string())
      },
      _ => None,
    };

  if receiver
    .iter()
    .chain(args.iter())
    .any(|value| matches!(value, EvaluateResultValue::ThemeRef(_)))
  {
    return None;
  }
  let receiver = match receiver.as_ref() {
    Some(v) => {
      let value = bridge.input(v)?;
      if let Some(name) = bound_receiver_name.as_deref()
        && native::enforce_result_limits(&value).is_none()
      {
        let reason = native::quota_refusal()
          .map(|refusal| quota_reason(refusal, QuotaBoundary::Binding(name)))
          .unwrap_or_else(|| "Static evaluation exceeded its resource limit.".into());
        return Some(Err(reason));
      }
      Some(value)
    },
    None => None,
  };
  let named_arguments = call
    .arguments
    .iter()
    .map(
      |argument| match argument.as_expression().map(normalize_expr) {
        Some(Expr::Identifier(ident)) if bridge.traversal.declaration_of(&**ident).is_some() => {
          Some(ident.name.to_string())
        },
        _ => None,
      },
    )
    .collect::<Vec<_>>();
  let args = args
    .iter()
    .map(|arg| bridge.input(arg))
    .collect::<Option<Vec<_>>>()?;
  if call
    .arguments
    .iter()
    .all(|argument| !matches!(argument, Argument::SpreadElement(_)))
  {
    for (value, name) in args.iter().zip(named_arguments) {
      if let Some(name) = name
        && native::enforce_result_limits(value).is_none()
      {
        return Some(Err(
          native::quota_refusal()
            .map(|refusal| quota_reason(refusal, QuotaBoundary::Binding(&name)))
            .unwrap_or_else(|| "Static evaluation exceeded its resource limit.".into()),
        ));
      }
    }
  }
  if namespace.is_none()
    && receiver.is_none()
    && method == "Array"
    && let [Value::Number(length)] = args.as_slice()
    && (!length.is_finite() || *length < 0.0 || length.fract() != 0.0 || *length > u32::MAX as f64)
  {
    return Some(Err(unfoldable_call("Array")));
  }
  let result = native::apply(
    namespace.as_deref(),
    &method,
    receiver.as_ref(),
    &args,
    &mut bridge,
  );
  match result.and_then(|result| bridge.out(result)) {
    Some(value) => Some(Ok(value)),
    None => Some(Err(bridge.failure.as_ref().map_or_else(
      || {
        if let Some(refusal) = native::quota_refusal() {
          quota_reason(refusal, QuotaBoundary::Call(&method))
        } else if let Some(limit) = native::result_depth_refusal() {
          stylex_constants::constants::evaluation_errors::expression_too_deep(limit)
        } else if native::budget_exhausted() {
          "Static evaluation exceeded its resource limit.".into()
        } else {
          "Unsupported expression: CallExpression\n\n".into()
        }
      },
      |error| error.message.clone(),
    ))),
  }
}

/// Whether this property read names one of the array methods that mutate.
fn is_a_mutating_array_method(prop: MemberProp<'_, '_>) -> bool {
  let name = match prop {
    MemberProp::Ident(key) => Some(key.name.to_string()),
    MemberProp::Computed(key) => match normalize_expr(key) {
      Expr::StringLiteral(key) => key.value.as_str().map(str::to_owned),
      _ => None,
    },
    MemberProp::PrivateName(_) => None,
  };

  name.is_some_and(|name| {
    stylex_constants::constants::common::MUTATING_ARRAY_METHODS.contains(name.as_str())
  })
}

/// Whether this name is a binding the module declared with an array written in its initializer.
fn names_a_written_array<'a>(ident: &Ident<'a>, traversal: &StateManager<'a>) -> bool {
  traversal
    .declaration_of(ident)
    .and_then(|declarator| declarator.init.as_ref())
    .is_some_and(|init| matches!(normalize_expr(init), Expr::ArrayExpression(_)))
}

pub(super) fn primitive_binary<'a>(
  op: BinaryOp,
  left: &EvaluateResultValue<'a>,
  right: &EvaluateResultValue<'a>,
  traversal: &mut StateManager<'a>,
) -> Option<EvaluateResultValue<'a>> {
  if matches!(
    op,
    BinaryOp::EqEq | BinaryOp::NotEq | BinaryOp::EqEqEq | BinaryOp::NotEqEq
  ) && let Some(equal) = shared_identity(left, right)
  {
    return Some(expr_value(
      traversal.allocator(),
      create_bool_expr(
        traversal.builder(),
        if matches!(op, BinaryOp::NotEq | BinaryOp::NotEqEq) {
          !equal
        } else {
          equal
        },
      ),
    ));
  }
  let mut bridge = Bridge {
    failure: None,
    traversal,
  };

  if matches!(left, EvaluateResultValue::ThemeRef(_))
    || matches!(right, EvaluateResultValue::ThemeRef(_))
  {
    return None;
  }
  let left = bridge.input(left)?;
  let right = bridge.input(right)?;
  let object = |value: &Value| {
    matches!(
      value,
      Value::Array(_) | Value::Object(_) | Value::NullObject(_)
    )
  };
  if matches!(
    op,
    BinaryOp::EqEq | BinaryOp::NotEq | BinaryOp::EqEqEq | BinaryOp::NotEqEq
  ) && object(&left)
    && object(&right)
  {
    return None;
  }
  let result = native::binary(&left, &right, op)?;
  if op == BinaryOp::Add && result.is_string() {
    let units = match &result {
      Value::String(text) => text.encode_utf16().count(),
      Value::Utf16(text) => text.len(),
      _ => unreachable!(),
    };
    let limit = bridge.traversal.character_ceiling();
    if units > limit {
      return native::refuse_quota(native::QuotaKind::Characters, limit, units);
    }
  }
  bridge.out(result)
}

pub(super) fn native_result<'a>(
  value: Value,
  traversal: &StateManager<'a>,
) -> Option<EvaluateResultValue<'a>> {
  Some(match value {
    Value::Function(function) => {
      EvaluateResultValue::Callback(kept_callback(&function, traversal)?)
    },
    Value::OpaqueObject(id) => EvaluateResultValue::ThemeRef(carried_group::resolve(id)?),
    Value::Array(values) => EvaluateResultValue::NativeArray(values),
    Value::Object(values) => object_result(values, false, traversal)?,
    Value::NullObject(values) => object_result(values, true, traversal)?,
    value => expr_value(
      traversal.allocator(),
      expression_out(traversal.builder(), value)?,
    ),
  })
}
fn object_result<'a>(
  values: Rc<IndexMap<String, Value>>,
  null_prototype: bool,
  traversal: &StateManager<'a>,
) -> Option<EvaluateResultValue<'a>> {
  Some(EvaluateResultValue::Object(Rc::new(
    stylex_state::evaluate_result_value::EvaluatedObject {
      entries: values
        .iter()
        .map(|(key, value)| Some((key.clone(), native_result(value.clone(), traversal)?)))
        .collect::<Option<_>>()?,
      null_prototype,
      custom_prototype: false,
      prototype: None,
      builtin_prototype: false,
    },
  )))
}
pub fn native_array_expr<'a>(b: &AstBuilder<'a>, values: &[Value]) -> Option<Expr<'a>> {
  Some(create_array_expression(
    b,
    values
      .iter()
      .cloned()
      .map(|value| {
        if matches!(value, Value::Hole) {
          Some(stylex_ast::ast::factories::create_array_hole(b))
        } else {
          Some(create_array_element(expression_out(b, value)?))
        }
      })
      .collect::<Option<_>>()?,
  ))
}

fn shared_identity<'a>(
  left: &EvaluateResultValue<'a>,
  right: &EvaluateResultValue<'a>,
) -> Option<bool> {
  match (left, right) {
    (EvaluateResultValue::Object(a), EvaluateResultValue::Object(b)) => Some(Rc::ptr_eq(a, b)),
    (EvaluateResultValue::SharedArray(a), EvaluateResultValue::SharedArray(b)) => {
      Some(Rc::ptr_eq(a, b))
    },
    (EvaluateResultValue::NativeArray(a), EvaluateResultValue::NativeArray(b)) => {
      Some(Rc::ptr_eq(a, b))
    },
    (EvaluateResultValue::Callback(a), EvaluateResultValue::Callback(b)) => Some(Rc::ptr_eq(a, b)),
    _ => None,
  }
}

/// A property key written as a string, or as an integer, read as its name.
fn own_key_name(value: &EvaluateResultValue<'_>) -> Option<String> {
  match value {
    EvaluateResultValue::Expr(Expr::StringLiteral(string)) => string.value.as_str().map(str::to_owned),
    EvaluateResultValue::Expr(Expr::NumericLiteral(number))
      if number.value.fract() == 0.0 && number.value.abs() < 1e15 && number.value != 0.0 =>
    {
      Some(format!("{}", number.value as i64))
    },
    _ => None,
  }
}
