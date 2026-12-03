use super::super::*;
use stylex_ast::ast::convertors::big_int_digits;
use stylex_macros::deopt_unsupported;
use stylex_utils::number::to_js_string;

/// The own enumerable properties a spread operand contributes, mirroring `Object.assign({}, value)` — which is literally what the reference implementation calls, on a real JavaScript value, at this point.
fn indexed_props<'a>(
  b: &AstBuilder<'a>,
  elements: impl ExactSizeIterator<Item = Option<Expr<'a>>>,
) -> Option<Vec<PropOrSpread<'a>>> {
  let mut props = Vec::with_capacity(elements.len());
  let mut key = IndexKey::default();

  for (index, element) in elements.enumerate() {
    props.push(create_ident_key_value_prop(b, key.of(index), element?));
  }

  Some(props)
}

/// The own enumerable properties a spread operand contributes, as arena clones.
pub fn spread_own_properties<'a>(
  b: &AstBuilder<'a>,
  value: EvaluateResultValue<'a>,
) -> Option<Vec<PropOrSpread<'a>>> {
  let allocator = b.allocator();
  match value {
    EvaluateResultValue::Expr(Expr::ObjectExpression(object)) => Some(
      object
        .properties
        .iter()
        .map(|prop| clone_keep(prop, allocator))
        .collect(),
    ),

    // An astral character occupies two of them and each is a lone surrogate, which no Rust string can hold — upstream duly emits two replacement characters into the stylesheet.
    EvaluateResultValue::Expr(Expr::StringLiteral(strng)) => {
      let units = strng.value.encode_utf16().collect::<Vec<u16>>();
      indexed_props(
        b,
        units
          .iter()
          .map(|unit| Some(super::super::host_values::utf16_expr(b, &[*unit]))),
      )
    },

    EvaluateResultValue::Vec(items) => indexed_props(
      b,
      items.iter().map(|item| match item {
        EvaluateResultValue::Vec(nested) => evaluate_result_vec_to_array_expr(b, nested),
        _ => item.as_expr().map(|expr| clone_keep(expr, allocator)),
      }),
    ),

    // SWC read a spread element's operand as the element.
    EvaluateResultValue::Expr(Expr::ArrayExpression(array)) => indexed_props(
      b,
      array.elements.iter().map(|elem| match elem {
        ArrayExpressionElement::Elision(_) => None,
        ArrayExpressionElement::SpreadElement(spread) => {
          Some(clone_keep(&spread.argument, allocator))
        },
        elem => elem.as_expression().map(|elem| clone_keep(elem, allocator)),
      }),
    ),

    EvaluateResultValue::Expr(
      Expr::NumericLiteral(_)
      | Expr::BooleanLiteral(_)
      | Expr::NullLiteral(_)
      | Expr::ArrowFunctionExpression(_)
      | Expr::FunctionExpression(_),
    )
    | EvaluateResultValue::Callback(_) => Some(vec![]),

    // A folded function map or function config is a plain object upstream, not a function, so its keys are own enumerable properties and a spread of it contributes every one.
    value
    @ (EvaluateResultValue::FunctionConfig(_) | EvaluateResultValue::FunctionConfigMap(_)) => {
      function_fold_to_object(b, &value).map(|object| object.properties.into_iter().collect())
    },

    EvaluateResultValue::Expr(Expr::Identifier(ident))
      if is_global_spelled_as_an_identifier(ident) =>
    {
      Some(vec![])
    },

    _ => None,
  }
}

pub(in super::super) fn evaluate<'a>(
  obj_path: &ObjectLit<'a>,
  path: &Expr<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> Option<EvaluateResultValue<'a>> {
  if let Some(value) = super::super::plain_fold::plain_object_lane(obj_path, state, traversal_state)
  {
    return Some(value);
  }
  let allocator = state.allocator;
  let b = state.builder();
  let refusal_path = path;
  let mut props = Vec::with_capacity(obj_path.properties.len());
  // Every entry in order; read back only when the object turns out typed, a later write of a
  // key winning as it does in a map.
  let mut typed_entries: Vec<(String, EvaluateResultValue<'a>)> = Vec::new();
  let mut typed = false;
  let mut null_prototype = false;
  let mut custom_prototype = false;
  // Whether the prototype chain still has Object.prototype's `__proto__` setter.
  let mut setter = Setter::Present;
  let mut prototype: Option<Rc<stylex_state::evaluate_result_value::EvaluatedObject<'a>>> = None;
  let mut builtin_prototype = false;

  for prop in &obj_path.properties {
    match prop {
      PropOrSpread::SpreadProperty(prop) => {
        let spread_expression = evaluate_cached(&prop.argument, state, traversal_state, fns);

        if !state.confident {
          let reason = state
            .deopt_reason
            .as_deref()
            .unwrap_or("unknown error")
            .to_string();

          return deopt(refusal_path, state, &reason);
        }

        if let Some(value) = spread_expression.as_ref() {
          let entries =
            match super::super::enumerable_values::enumerable_values(value, traversal_state) {
              Ok(entries) => entries,
              Err(error) => return deopt(&prop.argument, state, &error.message),
            };
          if let Some(entries) = entries {
            if entries.values().any(|value| {
              matches!(value, EvaluateResultValue::Vec(items)
                if evaluate_result_vec_to_array_expr(&b, items).is_none())
            }) {
              deopt_unsupported!(deopt, refusal_path, state, SPREAD_PROPERTIES_UNREADABLE);
            }
            let mut added = Vec::with_capacity(entries.len());
            for (key, value) in entries {
              // A spread assigns each entry (Object.assign), so an own `__proto__` entry runs
              // the setter as a written one does.
              if key == "__proto__" && setter != Setter::Absent {
                if assign_proto(
                  &value,
                  &mut null_prototype,
                  &mut custom_prototype,
                  &mut setter,
                  &mut prototype,
                  &mut builtin_prototype,
                )
                  .is_none()
                {
                  deopt_unsupported!(deopt, refusal_path, state, ILLEGAL_PROP_VALUE);
                }
                continue;
              }
              typed_entries.push((key.clone(), value));
              added.push(create_ident_key_value_prop(&b, &key, undefined_expr(&b)));
            }
            props = assign_props(props, added);
            typed = true;
            continue;
          }
        }
        let Some(new_props) = spread_expression.and_then(|value| spread_own_properties(&b, value))
        else {
          deopt_unsupported!(deopt, refusal_path, state, SPREAD_PROPERTIES_UNREADABLE);
        };
        // An own `__proto__` spread this way would be assigned through the setter; this
        // route writes properties, so it refuses.
        if new_props
          .iter()
          .filter_map(as_key_value)
          .any(|kv| key_value_name(kv) == "__proto__")
        {
          deopt_unsupported!(deopt, refusal_path, state, SPREAD_PROPERTIES_UNREADABLE);
        }

        let merged_object = assign_props(props, new_props);

        props = merged_object;

        continue;
      },
      PropOrSpread::ObjectProperty(prop) => {
        let form = prop_of(prop);
        if matches!(form, Prop::Method(_)) {
          // Babel rejects the ObjectMethod itself, not its containing object (evaluate-path.js:879-886).
          let fault = create_invalid_expr(&b, prop.span);
          return deopt(&fault, state, OBJECT_METHOD);
        }

        // A shorthand reads as the key-value pair it stands for. oxc already writes its key
        // and its value.

        match form {
          Prop::KeyValue(_) | Prop::Shorthand(_) => {
            let path_key_value: &ObjectProperty<'a> = prop;
            let key = match prop_name(path_key_value) {
              PropName::Ident(ident) => ident.name.as_str().to_owned(),

              PropName::Str(strng) => match strng.value.as_str() {
                Some(text) => text.to_string(),
                None => deopt_unsupported!(deopt, refusal_path, state, KEY_HAS_NO_NAME),
              },

              PropName::Num(num) => to_js_string(num.value),
              PropName::Computed(computed) => {
                let evaluated_result =
                  evaluate_with_functions(computed, traversal_state, Rc::clone(&state.functions));

                if !evaluated_result.confident {
                  let deopt_reason = state
                    .deopt_reason
                    .as_deref()
                    .unwrap_or(
                      evaluated_result
                        .reason
                        .as_deref()
                        .unwrap_or("unknown error"),
                    )
                    .to_string();

                  let deopt_path = evaluated_result.deopt.unwrap_or(refusal_path);

                  return deopt(deopt_path, state, &deopt_reason);
                }

                let named = evaluated_result
                  .value
                  .as_ref()
                  .and_then(|value| evaluate_result_as_expr(&b, value))
                  .and_then(|expr| coercions::to_js_string(&expr));

                let Some(text) = named else {
                  deopt_unsupported!(deopt, refusal_path, state, KEY_HAS_NO_NAME);
                };

                text
              },
              PropName::BigInt(big_int) => big_int_digits(big_int.value.as_str()),
              PropName::PrivateName(_) => {
                deopt_unsupported!(deopt, refusal_path, state, KEY_HAS_NO_NAME)
              },
            };

            let eval_value = evaluate_with_functions(
              &path_key_value.value,
              traversal_state,
              Rc::clone(&state.functions),
            );

            if !eval_value.confident {
              let base_reason = state
                .deopt_reason
                .as_deref()
                .unwrap_or(eval_value.reason.as_deref().unwrap_or("unknown error"))
                .to_string();

              let deopt_path = eval_value.deopt.unwrap_or(refusal_path);

              return deopt(deopt_path, state, &base_reason);
            }

            let Some(value) = eval_value.value else {
              deopt_unsupported!(
                deopt,
                refusal_path,
                state,
                format!(
                  "Value of key '{}' has no compile-time value, but got {}",
                  key,
                  get_expr_node_kind(&path_key_value.value)
                )
                .as_ref()
              );
            };

            // A value this evaluator cannot write down is a refusal, never an omission.
            // Babel evaluates an object by assigning each property in order, for every
            // spelling of the key: `__proto__` runs Object.prototype's setter, which sets the
            // prototype to an object or null and ignores anything else, while the prototype
            // chain has that setter; without it the key is an own property.
            if key == "__proto__" && setter != Setter::Absent {
              if assign_proto(
                  &value,
                  &mut null_prototype,
                  &mut custom_prototype,
                  &mut setter,
                  &mut prototype,
                  &mut builtin_prototype,
                )
                .is_none()
              {
                deopt_unsupported!(deopt, refusal_path, state, ILLEGAL_PROP_VALUE);
              }
              typed = true;
              continue;
            }
            if key == "__proto__" {
              // An own property of a null-prototype object, kept in its typed entries.
              typed = true;
            }
            typed_entries.push((key.clone(), value.clone()));
            if matches!(
              value,
              EvaluateResultValue::Callback(_)
                | EvaluateResultValue::Host(_)
                | EvaluateResultValue::Object(_)
            ) {
              typed = true;
              props.push(create_ident_key_value_prop(&b, &key, undefined_expr(&b)));
              continue;
            }
            let value = match value {
              EvaluateResultValue::NativeArray(values) => {
                match super::super::native_call::native_array_expr(&b, &values) {
                  Some(expr) => expr,
                  None => {
                    typed = true;
                    props.push(create_ident_key_value_prop(&b, &key, undefined_expr(&b)));
                    continue;
                  },
                }
              },
              EvaluateResultValue::SharedArray(values) => {
                match evaluate_result_vec_to_array_expr(&b, &values) {
                  Some(expr) => expr,
                  None => {
                    typed = true;
                    props.push(create_ident_key_value_prop(&b, &key, undefined_expr(&b)));
                    continue;
                  },
                }
              },
              EvaluateResultValue::Expr(expr) => clone_keep(expr, allocator),
              EvaluateResultValue::Vec(items) => {
                match evaluate_result_vec_to_array_expr(&b, &items) {
                  Some(expr) => expr,
                  None => {
                    deopt_unsupported!(deopt, refusal_path, state, ILLEGAL_PROP_ARRAY_VALUE)
                  },
                }
              },

              value => match function_fold_to_object(&b, &value) {
                Some(object) => Expr::ObjectExpression(arena_box(&b, object)),
                None => deopt_unsupported!(deopt, refusal_path, state, ILLEGAL_PROP_VALUE),
              },
            };

            props.push(create_ident_key_value_prop(&b, &key, value));
          },

          _ => {
            let fault = create_invalid_expr(&b, prop.span);
            return deopt(&fault, state, OBJECT_METHOD);
          },
        }
      },
    }
  }

  let props = order_own_keys(remove_duplicates(props));
  if typed {
    let mut typed_entries: IndexMap<String, EvaluateResultValue<'a>> =
      typed_entries.into_iter().collect();
    let mut entries = IndexMap::default();
    for prop in &props {
      if let Some(kv) = as_key_value(prop) {
        let key = key_value_name(kv).into_owned();
        entries.insert(
          key.clone(),
          typed_entries
            .shift_remove(&key)
            .unwrap_or_else(|| kept_expr_value(allocator, &kv.value)),
        );
      }
    }
    return Some(EvaluateResultValue::Object(Rc::new(
      stylex_state::evaluate_result_value::EvaluatedObject {
        entries,
        null_prototype,
        custom_prototype,
        prototype,
        builtin_prototype,
      },
    )));
  }
  Some(expr_value(allocator, create_object_expression(&b, props)))
}

#[cfg(test)]
#[path = "tests/object_shape_tests.rs"]
mod object_shape_tests;

#[cfg(test)]
#[path = "tests/object_key_tests.rs"]
mod object_key_tests;

/// Whether an object's prototype chain has Object.prototype's `__proto__` setter.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Setter {
  Present,
  /// A null prototype, or one whose own chain ends in null: `__proto__` is an own key.
  Absent,
  /// A prototype the evaluator does not model: a later `__proto__` refuses.
  Unknown,
}

/// What assigning a value to `__proto__` does through Object.prototype's setter.
enum ProtoAssignment {
  /// The prototype becomes null.
  Null,
  /// The prototype becomes an empty ordinary object, which reads as the
  /// default one.
  EmptyOrdinary,
  /// The prototype becomes an object whose chain reaches Object.prototype.
  Ordinary,
  /// The prototype becomes an object whose own prototype is null.
  NullChain,
  /// The prototype becomes an object whose chain the evaluator does not model.
  Unmodeled,
  /// A primitive: nothing changes.
  Ignored,
}

/// Applies a `__proto__` assignment of `value` through the setter, or `None` for a value
/// whose kind the evaluator does not know.
fn assign_proto<'a>(
  value: &EvaluateResultValue<'a>,
  null_prototype: &mut bool,
  custom_prototype: &mut bool,
  setter: &mut Setter,
  prototype: &mut Option<Rc<stylex_state::evaluate_result_value::EvaluatedObject<'a>>>,
  builtin_prototype: &mut bool,
) -> Option<()> {
  if *setter == Setter::Unknown {
    return None;
  }
  let assignment = proto_assignment(value)?;
  if !matches!(assignment, ProtoAssignment::Ignored) {
    *prototype = match assignment {
      ProtoAssignment::Ordinary | ProtoAssignment::NullChain => known_prototype(value),
      _ => None,
    };
    *builtin_prototype = matches!(assignment, ProtoAssignment::Ordinary)
      && prototype.is_none()
      && is_array_or_function(value);
  }
  match assignment {
    ProtoAssignment::Null => {
      *null_prototype = true;
      *custom_prototype = false;
      *setter = Setter::Absent;
    },
    ProtoAssignment::EmptyOrdinary => {
      *null_prototype = false;
      *custom_prototype = false;
    },
    ProtoAssignment::Ordinary => {
      *null_prototype = false;
      *custom_prototype = true;
    },
    ProtoAssignment::NullChain => {
      *null_prototype = false;
      *custom_prototype = true;
      *setter = Setter::Absent;
    },
    ProtoAssignment::Unmodeled => {
      *null_prototype = false;
      *custom_prototype = true;
      *setter = Setter::Unknown;
    },
    ProtoAssignment::Ignored => {},
  }
  Some(())
}

/// How a `__proto__` assignment of `value` acts, or `None` for a value whose kind the
/// evaluator does not know.
fn proto_assignment(value: &EvaluateResultValue<'_>) -> Option<ProtoAssignment> {
  use stylex_structures::stylex_env::HostValue;
  Some(match value {
    EvaluateResultValue::Null => ProtoAssignment::Null,
    EvaluateResultValue::Host(host) => match &host.value {
      HostValue::Null => ProtoAssignment::Null,
      HostValue::Undefined
      | HostValue::Bool(_)
      | HostValue::Number(_)
      | HostValue::String(_)
      | HostValue::Utf16(_) => ProtoAssignment::Ignored,
      HostValue::Object(entries) if entries.is_empty() => ProtoAssignment::EmptyOrdinary,
      HostValue::Object(_) | HostValue::Array(_) => ProtoAssignment::Ordinary,
      _ => ProtoAssignment::Unmodeled,
    },
    EvaluateResultValue::Object(object) => {
      if object.null_prototype {
        ProtoAssignment::NullChain
      } else if object.custom_prototype {
        // Its own chain, when known, decides whether the setter stays.
        if object.reaches_object_prototype() {
          ProtoAssignment::Ordinary
        } else if ends_in_null(object) {
          ProtoAssignment::NullChain
        } else {
          ProtoAssignment::Unmodeled
        }
      } else if object.entries.is_empty() {
        ProtoAssignment::EmptyOrdinary
      } else {
        ProtoAssignment::Ordinary
      }
    },
    EvaluateResultValue::Vec(_)
    | EvaluateResultValue::NativeArray(_)
    | EvaluateResultValue::SharedArray(_)
    | EvaluateResultValue::Callback(_) => ProtoAssignment::Ordinary,
    EvaluateResultValue::Expr(expr) => match expr {
      Expr::NullLiteral(_) => ProtoAssignment::Null,
      // An object the evaluator kept as written has no `__proto__` key.
      Expr::ObjectExpression(object) if object.properties.is_empty() => {
        ProtoAssignment::EmptyOrdinary
      },
      Expr::ObjectExpression(_)
      | Expr::ArrayExpression(_)
      | Expr::FunctionExpression(_)
      | Expr::ArrowFunctionExpression(_) => ProtoAssignment::Ordinary,
      Expr::StringLiteral(_)
      | Expr::NumericLiteral(_)
      | Expr::BooleanLiteral(_)
      | Expr::BigIntLiteral(_) => ProtoAssignment::Ignored,
      Expr::TemplateLiteral(template) if template.expressions.is_empty() => {
        ProtoAssignment::Ignored
      },
      Expr::Identifier(ident) if ident.name == "undefined" => ProtoAssignment::Ignored,
      Expr::UnaryExpression(unary) if unary.operator.is_void() => ProtoAssignment::Ignored,
      _ => return None,
    },
    _ => ProtoAssignment::Unmodeled,
  })
}

/// The object a prototype assignment of `value` installs, when the evaluator can read it.
fn known_prototype<'a>(
  value: &EvaluateResultValue<'a>,
) -> Option<Rc<stylex_state::evaluate_result_value::EvaluatedObject<'a>>> {
  match value {
    EvaluateResultValue::Object(object) => Some(Rc::clone(object)),
    EvaluateResultValue::Expr(Expr::ObjectExpression(object)) => {
      let mut entries = IndexMap::default();
      for prop in &object.properties {
        let kv = as_key_value(prop)?;
        entries.insert(
          key_value_name(kv).into_owned(),
          EvaluateResultValue::Expr(&kv.value),
        );
      }
      Some(Rc::new(stylex_state::evaluate_result_value::EvaluatedObject {
        entries,
        null_prototype: false,
        custom_prototype: false,
        prototype: None,
        builtin_prototype: false,
      }))
    },
    _ => None,
  }
}

/// Whether a known prototype chain ends in null.
fn ends_in_null(object: &stylex_state::evaluate_result_value::EvaluatedObject<'_>) -> bool {
  if object.null_prototype {
    return true;
  }
  object.custom_prototype
    && !object.builtin_prototype
    && object.prototype.as_deref().is_some_and(ends_in_null)
}

/// Whether `value` is an array or a function (whose prototypes reach
/// Object.prototype).
fn is_array_or_function(value: &EvaluateResultValue<'_>) -> bool {
  matches!(
    value,
    EvaluateResultValue::Vec(_)
      | EvaluateResultValue::NativeArray(_)
      | EvaluateResultValue::SharedArray(_)
      | EvaluateResultValue::Callback(_)
      | EvaluateResultValue::Expr(
        Expr::ArrayExpression(_) | Expr::FunctionExpression(_) | Expr::ArrowFunctionExpression(_)
      )
  )
}
