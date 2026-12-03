use super::*;
use stylex_oxc_ast::{
  ast::BindingPattern,
  visit::{Visit, walk},
};
use stylex_state::evaluate_result_value::HostedValue;
use stylex_state::state_manager::evaluation_scope::{
  CallbackPublication, HeapRc, publish_effects, unreplayable_effects,
};
use stylex_structures::stylex_env::{
  HostCallbackFailure, HostEnv, HostError, HostResult, HostValue,
};

pub(super) fn host_result<'a>(
  allocator: &'a Allocator,
  value: HostValue,
  receiver: Option<HostValue>,
) -> EvaluateResultValue<'a> {
  match value {
    HostValue::Array(values) => EvaluateResultValue::SharedArray(Rc::new(
      values
        .into_iter()
        .map(|value| host_result(allocator, value, None))
        .collect(),
    )),
    HostValue::Object(values) => EvaluateResultValue::Object(Rc::new(
      stylex_state::evaluate_result_value::EvaluatedObject {
        entries: values
          .into_iter()
          .map(|(key, value)| (key, host_result(allocator, value, None)))
          .collect(),
        null_prototype: false,
        custom_prototype: false,
        prototype: None,
        builtin_prototype: false,
      },
    )),
    value => match host_primitive_expr(&AstBuilder::new(allocator), &value) {
      Some(expr) => expr_value(allocator, expr),
      None => EvaluateResultValue::Host(HostedValue {
        value,
        receiver: receiver.unwrap_or(HostValue::Undefined),
      }),
    },
  }
}
pub(super) fn get<'a>(
  value: &HostedValue,
  key: &str,
  traversal: &StateManager<'a>,
) -> HostResult<EvaluateResultValue<'a>> {
  let Some(environment) = traversal.host_environment() else {
    return Err(error("JavaScript host is not configured."));
  };
  let HostValue::Ref(reference) = &value.value else {
    return Err(error("Could not determine the property being accessed."));
  };
  stylex_js::native::observe_host_operation();
  Ok(host_result(
    traversal.allocator(),
    super::host_effects::operation(traversal, environment.host.clone(), || {
      environment.host.get(reference, key)
    })?,
    Some(value.value.clone()),
  ))
}
pub(super) fn call<'a>(
  value: &HostedValue,
  args: &[EvaluateResultValue<'a>],
  traversal: &StateManager<'a>,
) -> HostResult<EvaluateResultValue<'a>> {
  let _depth = stylex_js::native::enter_evaluation_depth()
    .ok_or_else(|| error("Static evaluation exceeded its resource limit."))?;
  stylex_js::native::charge_work(1)
    .ok_or_else(|| error("Static evaluation exceeded its resource limit."))?;
  let Some(environment) = traversal.host_environment() else {
    return Err(error("JavaScript host is not configured."));
  };
  let HostValue::Ref(reference) = &value.value else {
    return Err(error("Referenced value is not callable."));
  };
  let args = args
    .iter()
    .map(|value| argument(value, traversal, environment.host.clone()))
    .collect::<HostResult<Vec<_>>>()?;
  stylex_js::native::observe_host_operation();
  Ok(host_result(
    traversal.allocator(),
    super::host_effects::operation(traversal, environment.host.clone(), || {
      environment.host.call(reference, &value.receiver, &args)
    })?,
    None,
  ))
}
pub(super) fn argument<'a>(
  value: &EvaluateResultValue<'a>,
  traversal: &StateManager<'a>,
  host: Rc<dyn HostEnv>,
) -> HostResult<HostValue> {
  if matches!(
    value,
    EvaluateResultValue::Expr(Expr::ObjectExpression(_) | Expr::ArrayExpression(_))
  ) {
    let shared = super::heap_values::share(value.clone());
    if let Some(reference) = super::heap_values::adopt(&shared, traversal)? {
      return Ok(HostValue::Ref(reference));
    }
  }
  if let Some(reference) = super::heap_values::adopt(value, traversal)? {
    return Ok(HostValue::Ref(reference));
  }
  match value {
    EvaluateResultValue::SharedArray(values) => Ok(HostValue::Array(
      values
        .iter()
        .map(|value| argument(value, traversal, host.clone()))
        .collect::<HostResult<_>>()?,
    )),
    EvaluateResultValue::NativeArray(values) => Ok(HostValue::Array(
      values
        .iter()
        .cloned()
        .map(|value| {
          let value = super::native_call::native_result(value, traversal)
            .ok_or_else(|| error("Unsupported array element."))?;
          argument(&value, traversal, host.clone())
        })
        .collect::<HostResult<_>>()?,
    )),
    EvaluateResultValue::Object(value) => Ok(HostValue::Object(
      value
        .entries
        .iter()
        .map(|(key, value)| Ok((key.clone(), argument(value, traversal, host.clone())?)))
        .collect::<HostResult<_>>()?,
    )),
    EvaluateResultValue::Host(value) => Ok(value.value.clone()),
    EvaluateResultValue::Vec(values) => Ok(HostValue::Array(
      values
        .iter()
        .map(|v| argument(v, traversal, host.clone()))
        .collect::<HostResult<_>>()?,
    )),
    EvaluateResultValue::Null => Ok(HostValue::Undefined),
    EvaluateResultValue::Expr(expr) => expression(expr),
    EvaluateResultValue::Callback(callback) => {
      let allocation: HeapRc<'a> = callback.clone();
      let heap = traversal.evaluation_heap();
      let host_owner = host.owner();
      if let Some(value) = heap.as_ref().borrow().function(host_owner, &allocation) {
        return Ok(value);
      }
      let callback = callback.clone();
      let mut snapshot = callback_snapshot(&callback, traversal)?;
      let Some(body) = callback.original.get_expression() else {
        return Err(error("Unsupported compiler callback body."));
      };
      snapshot.observe_calls_in(body);
      let registered = match traversal.callback_scope() {
        // The host may hold the function past the transform; the scope keeps the arena it
        // borrows alive until the host drops it (`stylex_state::callback_scope`).
        Some(scope) => {
          let states = std::cell::RefCell::new(Vec::<StateManager<'a>>::new());
          let owner = host.clone();
          let allocator = traversal.allocator();
          let budget = callback
            .budget
            .as_ref()
            .and_then(|lease| lease.upgrade())
            .or_else(stylex_js::native::capture_budget);
          let function = scope.register(Rc::new(move |_this, args| {
            let run = || {
              let mut local = match states.borrow_mut().pop() {
                Some(local) => local,
                None => snapshot.spawn().ok_or_else(|| HostCallbackFailure {
                  error: error("Static evaluation exceeded its resource limit."),
                  cause: None,
                })?,
              };
              let _causal = super::callback_failure::CausalInvocation::enter();
              let publication = CallbackPublication::install();
              let args = args
                .iter()
                .cloned()
                .map(|value| host_result(allocator, value, None))
                .collect();
              let evaluated = callback(args, &mut local);
              let effects = publication.harvest(&mut local);
              let incomplete = unreplayable_effects(&local).is_some();
              if !effects.is_empty() && !publish_effects(effects) {
                return Err(HostCallbackFailure {
                  error: error("Compiler callback effects require an active evaluation owner."),
                  cause: None,
                });
              }
              if incomplete {
                return Err(HostCallbackFailure {
                  error: error("Compiler callback produced unsupported registration effects."),
                  cause: None,
                });
              }
              let result = match evaluated {
                Ok(value) => argument(&value, &local, owner.clone())
                  .map_err(|error| HostCallbackFailure { error, cause: None }),
                Err(failure) => Err(HostCallbackFailure {
                  error: error(&failure.message),
                  cause: Some(Rc::new(failure)),
                }),
              };
              states.borrow_mut().push(local);
              result
            };
            match &budget {
              Some(budget) => stylex_js::native::with_captured_evaluation(budget, run),
              None => stylex_js::native::with_isolated_evaluation(|| {
                stylex_js::native::with_evaluation(run)
              }),
            }
          }));
          host.register_causal_function(function)?
        },
        // No scope (a caller outside a transform): the function the host holds refuses.
        None => {
          drop(snapshot);
          host.register_causal_function(Rc::new(|_this, _args| {
            Err(HostCallbackFailure {
              error: error(UNREACHABLE_CALLBACK),
              cause: None,
            })
          }))?
        },
      };
      heap
        .borrow_mut()
        .record_function(host_owner, &allocation, registered.clone());
      Ok(registered)
    },
    _ => Err(error(
      "A compile-time value cannot be passed to the JavaScript host.",
    )),
  }
}
/// Why a compiler callback handed over outside a transform's callback scope refuses to run.
const UNREACHABLE_CALLBACK: &str =
  "A compiler callback cannot be called from the JavaScript host during static evaluation.";

fn expression(expr: &Expr<'_>) -> HostResult<HostValue> {
  Ok(match normalize_expr(expr) {
    Expr::StringLiteral(s) => {
      let units = s.value.encode_utf16().collect::<Vec<u16>>();
      match String::from_utf16(&units) {
        Ok(text) => HostValue::String(text),
        Err(_) => HostValue::Utf16(units.into()),
      }
    },
    Expr::NumericLiteral(n) => HostValue::Number(n.value),
    Expr::BooleanLiteral(b) => HostValue::Bool(b.value),
    Expr::NullLiteral(_) => HostValue::Null,
    Expr::Identifier(id) => match id.name.as_str() {
      "undefined" => HostValue::Undefined,
      "NaN" => HostValue::Number(f64::NAN),
      "Infinity" => HostValue::Number(f64::INFINITY),
      _ => return Err(error("Referenced constant is not defined.")),
    },
    Expr::UnaryExpression(u) => match stylex_oxc_ast::ops::UnaryOp::from(u.operator) {
      stylex_oxc_ast::ops::UnaryOp::Minus => match expression(&u.argument)? {
        HostValue::Number(n) => HostValue::Number(-n),
        _ => return Err(error("Unsupported expression: UnaryExpression")),
      },
      _ => return Err(error("Unsupported expression: UnaryExpression")),
    },
    Expr::ArrayExpression(a) => HostValue::Array(
      a.elements
        .iter()
        .map(|v| match v {
          ArrayExpressionElement::Elision(_) => Ok(HostValue::Undefined),
          ArrayExpressionElement::SpreadElement(spread) => expression(&spread.argument),
          v => match v.as_expression() {
            Some(v) => expression(v),
            None => Ok(HostValue::Undefined),
          },
        })
        .collect::<HostResult<_>>()?,
    ),
    Expr::ObjectExpression(o) => {
      let mut entries = Vec::with_capacity(o.properties.len());
      for prop in &o.properties {
        let PropOrSpread::ObjectProperty(prop) = prop else {
          return Err(error("Unsupported expression: SpreadElement"));
        };
        let Prop::KeyValue(kv) = prop_of(prop) else {
          return Err(error("Unsupported object method."));
        };
        let key = match prop_name(kv) {
          PropName::Ident(i) => i.name.to_string(),
          PropName::Str(s) => s
            .value
            .as_str()
            .ok_or_else(|| error("Unsupported object key."))?
            .to_owned(),
          PropName::Num(n) => stylex_js::native::number_string(n.value),
          _ => return Err(error("Unsupported object key.")),
        };
        entries.push((key, expression(&kv.value)?));
      }
      HostValue::Object(entries)
    },
    _ => return Err(error("Unsupported expression: Identifier")),
  })
}
fn error(message: &str) -> HostError {
  HostError {
    message: message.into(),
  }
}

fn callback_snapshot<'a>(
  callback: &stylex_state::types::EvaluationCallback<'a>,
  state: &StateManager<'a>,
) -> HostResult<stylex_state::state_manager::evaluation_scope::EvaluationSnapshot<'a>> {
  struct References<'a> {
    ids: rustc_hash::FxHashSet<Id<'a>>,
    depth: usize,
    limit: usize,
    refused: bool,
  }
  // SWC's visitor reached identifiers through every node, binding names and labels included;
  // oxc splits them into kinds, and SWC's `Ident` covers references and bindings.
  impl<'a> Visit<'a> for References<'a> {
    fn visit_expression(&mut self, node: &Expr<'a>) {
      if self.depth >= self.limit || stylex_js::native::charge_work(1).is_none() {
        self.refused = true;
        return;
      }
      self.depth += 1;
      walk::walk_expression(self, node);
      self.depth -= 1;
    }
    fn visit_identifier_reference(&mut self, node: &Ident<'a>) {
      self.ids.insert(node.to_id());
    }
    fn visit_binding_identifier(&mut self, node: &stylex_oxc_ast::ast::BindingIdentifier<'a>) {
      self.ids.insert(node.to_id());
    }
    fn visit_static_member_expression(
      &mut self,
      node: &stylex_oxc_ast::ast::StaticMemberExpression<'a>,
    ) {
      self.visit_expression(&node.object);
    }
    fn visit_private_field_expression(
      &mut self,
      node: &stylex_oxc_ast::ast::PrivateFieldExpression<'a>,
    ) {
      self.visit_expression(&node.object);
    }
    fn visit_object_property(&mut self, node: &ObjectProperty<'a>) {
      match prop_of(node) {
        Prop::Shorthand(ident) => self.visit_identifier_reference(ident),
        Prop::KeyValue(node) => {
          if let PropName::Computed(key) = prop_name(node) {
            self.visit_expression(key);
          }
          self.visit_expression(&node.value);
        },
        _ => walk::walk_object_property(self, node),
      }
    }
  }
  let Some(body) = callback.original.get_expression() else {
    return Err(error("Unsupported compiler callback body."));
  };
  let mut refs = References {
    ids: Default::default(),
    depth: 0,
    limit: 256,
    refused: false,
  };
  refs.visit_expression(body);
  for parameter in &callback.original.params.items {
    // SWC's `Pat::Ident` is a parameter with no default value.
    if parameter.initializer.is_none()
      && let BindingPattern::BindingIdentifier(parameter) = &parameter.pattern
    {
      refs.ids.remove(&parameter.to_id());
    }
  }
  if refs.refused {
    return Err(error("Static evaluation exceeded its resource limit."));
  }
  Ok(state.evaluation_snapshot_for(refs.ids))
}
