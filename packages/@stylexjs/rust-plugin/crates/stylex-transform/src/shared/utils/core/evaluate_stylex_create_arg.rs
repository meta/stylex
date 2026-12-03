use std::rc::Rc;

use stylex_ast::ast::objects::{assign_props, order_own_map_keys};
use stylex_css::css::common::get_number_suffix;
use stylex_macros::{stylex_panic, stylex_unimplemented};
use stylex_oxc_ast::{
  AstBuilder, DUMMY_SP, alloc_keep,
  allocator::{Allocator, Box as ArenaBox},
  ast::{
    BinaryOperator, Expression as Expr, ObjectExpression as ObjectLit,
    ObjectProperty as KeyValueProp, ObjectPropertyKind as PropOrSpread, UnaryOperator,
  },
  clone_keep,
};
use stylex_utils::collections::FxIndexMap as IndexMap;

use crate::shared::utils::validators::validate_dynamic_style_params;
use rustc_hash::FxHashMap;
use stylex_ast::ast::convertors::{
  create_ident_expr, create_null_expr, create_string_expr, normalize_expr,
};
use stylex_ast::ast::factories::{
  create_arrow_expression_with_params, create_bin_expr, create_binding_ident, create_call_expr,
  create_cond_expr, create_expr_or_spread, create_key_value_prop, create_object_expression,
  create_object_lit,
};
use stylex_ast::ast::plain::PlainObject;
use stylex_ast::ast::views::{Prop, as_key_value, prop_of};
use stylex_constants::constants::{
  length_units::LENGTH_UNITS,
  messages::{
    EVAL_RESULT_EXPECTED, ILLEGAL_NAMESPACE_VALUE, ILLEGAL_PROP_ARRAY_VALUE, ILLEGAL_PROP_VALUE,
    KEY_MUST_EVAL_TO_STRING, SPREAD_NOT_SUPPORTED, VALUE_NOT_EXPRESSION,
  },
  time_units::get_time_units,
};
use stylex_css::utils::pseudo::is_pseudo_selector;
use stylex_diagnostics::code_frame::build_code_frame_error_and_panic_at;
use stylex_evaluator::evaluate::{
  evaluate_obj_key, evaluate_result_vec_to_array_expr, evaluate_with_functions, fold_plain_object,
  function_fold_to_object, spread_own_properties,
};
use stylex_evaluator::evaluate_result::EvaluateResult;
use stylex_state::resolution::convertors::convert_expr_to_str;
use stylex_state::{
  evaluate_result_value::EvaluateResultValue,
  functions::FunctionMap,
  state_manager::StateManager,
  types::{DynamicFns, DynamicFunction, TInlineStyles},
};
use stylex_structures::inline_style::InlineStyle;
use stylex_utils::hash::{ExprKey, create_hash};

/// The key-value properties of an evaluated object; spreads and methods are dropped. The object
/// is moved into the arena so the properties can be held by reference.
fn key_value_props_of<'a>(
  allocator: &'a Allocator,
  object: ObjectLit<'a>,
) -> Vec<&'a KeyValueProp<'a>> {
  key_value_props_in(allocator.alloc(object))
}

/// [`key_value_props_of`] for an object already in the arena.
fn key_value_props_in<'a>(object: &'a ObjectLit<'a>) -> Vec<&'a KeyValueProp<'a>> {
  object.properties.iter().filter_map(as_key_value).collect()
}

/// SWC's `expanded_shorthand_prop(prop)` read as `Prop::KeyValue`: a key-value pair, or a
/// shorthand (which oxc already holds as its key and value).
fn expanded_key_value<'b, 'a>(prop: &'b KeyValueProp<'a>) -> Option<&'b KeyValueProp<'a>> {
  match prop_of(prop) {
    Prop::KeyValue(key_value) => Some(key_value),
    Prop::Shorthand(_) => Some(prop),
    _ => None,
  }
}

/// `text`, or the refusal for a key that spells no name (unreachable; excluded from coverage).
#[cfg_attr(coverage_nightly, coverage(off))]
fn or_refuse_nameless_key(text: Option<String>) -> String {
  match text {
    Some(text) => text,
    None => stylex_panic!("{}", KEY_MUST_EVAL_TO_STRING),
  }
}

/// The text a folded key spells.
fn key_text_of<'a>(
  key: &Expr<'a>,
  traversal_state: &mut StateManager<'a>,
  functions: &FunctionMap<'a>,
) -> String {
  or_refuse_nameless_key(convert_expr_to_str(key, traversal_state, functions))
}

/// `expr`, or the refusal for a key that folded to no expression (unreachable; excluded from
/// coverage).
#[cfg_attr(coverage_nightly, coverage(off))]
fn or_refuse_unfolded_key<'b, 'a>(expr: Option<&'b Expr<'a>>) -> &'b Expr<'a> {
  match expr {
    Some(expr) => expr,
    None => stylex_panic!("{}", EVAL_RESULT_EXPECTED),
  }
}

/// The name a namespace key expression spells, or `None` if it has no readable one.
fn namespace_key_of<'k>(key: &'k ExprKey<'_>) -> Option<&'k str> {
  match key.expr {
    Expr::StringLiteral(name) => name.value.as_str(),
    _ => None,
  }
}

/// The expression a style value carries, materializing folded function maps and arrays.
/// Theme references are refused as non-plain objects, matching the reference implementation.
fn materialize_style_value<'a>(
  value: Option<EvaluateResultValue<'a>>,
  value_path: &Expr<'a>,
  traversal_state: &mut StateManager<'a>,
) -> Expr<'a> {
  let b = &AstBuilder::new(traversal_state.allocator());
  match value {
    Some(EvaluateResultValue::Expr(expr)) => clone_keep(expr, traversal_state.allocator()),
    Some(
      value @ (EvaluateResultValue::Host(_)
      | EvaluateResultValue::Object(_)
      | EvaluateResultValue::SharedArray(_)
      | EvaluateResultValue::NativeArray(_)),
    ) => match stylex_evaluator::evaluate::materialize_result(&value, traversal_state) {
      Ok(Some(expr)) => expr,
      Ok(None) => {
        // Matches Babel: a non-materializable style leaf throws a plain Error.
        stylex_macros::stylex_error::mark_panic_plain();
        stylex_panic!("{}", ILLEGAL_PROP_VALUE)
      },
      Err(error) => stylex_panic!("{}", error),
    },
    Some(EvaluateResultValue::ThemeRef(_)) => {
      build_code_frame_error_and_panic_at(value_path, ILLEGAL_PROP_VALUE, traversal_state)
    },
    Some(EvaluateResultValue::Vec(items)) => match evaluate_result_vec_to_array_expr(b, &items) {
      Some(expr) => expr,
      None => {
        build_code_frame_error_and_panic_at(value_path, ILLEGAL_PROP_ARRAY_VALUE, traversal_state)
      },
    },
    value => match value
      .as_ref()
      .and_then(|value| function_fold_to_object(b, value))
    {
      Some(object) => {
        Expr::ObjectExpression(ArenaBox::new_in(object, &traversal_state.allocator()))
      },
      None => {
        build_code_frame_error_and_panic_at(value_path, VALUE_NOT_EXPRESSION, traversal_state)
      },
    },
  }
}

/// The namespaces of a `stylex.create` argument that folded as plain data
/// ([`fold_plain_object`]), by the address of the key the namespace map keeps for
/// them. Their entry in the map holds no properties.
pub type PlainNamespaces<'b, 'a> = FxHashMap<usize, PlainObject<'b, 'a>>;

/// The address [`PlainNamespaces`] knows a namespace key by.
pub fn plain_namespace_id(key: &ExprKey<'_>) -> usize {
  std::ptr::from_ref(key.expr) as usize
}

/// Files a namespace's properties, or its plain data, under its key; a repeated key keeps
/// its first position and spelling, as the map does.
fn insert_namespace<'b, 'a>(
  result_value: &mut IndexMap<ExprKey<'a>, Vec<&'a KeyValueProp<'a>>>,
  plain: &mut PlainNamespaces<'b, 'a>,
  key_expr: &'a Expr<'a>,
  properties: Vec<&'a KeyValueProp<'a>>,
  plain_object: Option<PlainObject<'b, 'a>>,
) {
  let (index, _) = result_value.insert_full(ExprKey::new(key_expr), properties);
  let Some(id) = result_value
    .get_index(index)
    .map(|(key, _)| plain_namespace_id(key))
  else {
    return;
  };
  match plain_object {
    Some(object) => {
      plain.insert(id, object);
    },
    None => {
      plain.remove(&id);
    },
  }
}

pub fn evaluate_stylex_create_arg<'b, 'a>(
  path: &'b Expr<'a>,
  traversal_state: &mut StateManager<'a>,
  functions: &Rc<FunctionMap<'a>>,
  plain: &mut PlainNamespaces<'b, 'a>,
) -> Box<EvaluateResult<'a>> {
  let allocator = traversal_state.allocator();
  // Read through parentheses, as the validator beside this reader does.
  match normalize_expr(path) {
    Expr::ObjectExpression(style_object) => {
      let mut result_value: IndexMap<ExprKey<'a>, Vec<&'a KeyValueProp<'a>>> = IndexMap::default();
      let mut fns: DynamicFns<'a> = IndexMap::default();

      for prop in &style_object.properties {
        match prop {
          PropOrSpread::SpreadProperty(_) => stylex_unimplemented!("{}", SPREAD_NOT_SUPPORTED),
          PropOrSpread::ObjectProperty(prop) => {
            match expanded_key_value(prop) {
              Some(key_value_prop) => {
                let key_result = evaluate_obj_key(key_value_prop, traversal_state, functions);

                if !key_result.confident {
                  // Matches Babel: no evaluator reason for a namespace key (deopt node kept).
                  return Box::new(EvaluateResult::refused(key_result.deopt, None));
                }

                let key_expr: &'a Expr<'a> = alloc_keep(
                  or_refuse_unfolded_key(
                    key_result
                      .value
                      .as_ref()
                      .and_then(EvaluateResultValue::as_expr),
                  ),
                  allocator,
                );
                let value_path = &key_value_prop.value;

                // Read through parentheses: `root: ((color) => ({ color }))` is a dynamic style.
                match normalize_expr(value_path) {
                  Expr::ArrowFunctionExpression(fn_path) => {
                    validate_dynamic_style_params(fn_path, &fn_path.params, traversal_state);

                    // SWC's `ArrowFunctionBody::Expr`: a concise body.
                    let concise_body = fn_path.get_expression();
                    match concise_body {
                      Some(expr) => {
                        if let Expr::ObjectExpression(fn_body_object) = normalize_expr(expr) {
                          let eval_result = evaluate_partial_object_recursively(
                            fn_body_object,
                            traversal_state,
                            functions,
                            None,
                          );

                          if !eval_result.confident {
                            let eval_result = *eval_result;
                            // Not `refused`: keeps the value the evaluation reached.
                            return Box::new(EvaluateResult {
                              confident: false,
                              deopt: eval_result.deopt,
                              reason: eval_result.reason,
                              value: eval_result.value,
                              inline_styles: None,
                              fns: None,
                            });
                          }

                          let eval_result = *eval_result;
                          let value: &'a ObjectLit<'a> = match eval_result.value {
                            Some(EvaluateResultValue::Expr(Expr::ObjectExpression(object))) => {
                              object
                            },
                            _ => stylex_panic!(
                              "Expected an object value in style evaluation, but received a different type."
                            ),
                          };

                          let key = key_text_of(key_expr, traversal_state, functions);

                          fns.insert(
                            key,
                            DynamicFunction {
                              original: alloc_keep(&**fn_path, allocator),
                              inline_styles: eval_result.inline_styles.unwrap_or_default(),
                            },
                          );

                          insert_namespace(
                            &mut result_value,
                            plain,
                            key_expr,
                            key_value_props_in(value),
                            None,
                          );
                        } else {
                          return evaluate_with_functions(
                            path,
                            traversal_state,
                            Rc::clone(functions),
                          );
                        }
                      },
                      // Block bodies are refused by the evaluator (lib/index.js:7016-7019).
                      None => {
                        return evaluate_with_functions(
                          path,
                          traversal_state,
                          Rc::clone(functions),
                        );
                      },
                    }
                  },
                  _ => {
                    // Plain data: the fold's answer, read without folding.
                    if let Some(object) = fold_plain_object(value_path, traversal_state, functions)
                    {
                      insert_namespace(
                        &mut result_value,
                        plain,
                        key_expr,
                        Vec::new(),
                        Some(object),
                      );
                      continue;
                    }

                    let val =
                      evaluate_with_functions(value_path, traversal_state, Rc::clone(functions));

                    if !val.confident {
                      // Keep the evaluator's message and deopt node verbatim, without a key prefix.
                      return val;
                    }

                    let b = &AstBuilder::new(allocator);
                    let value_to_insert = match val.value {
                      Some(EvaluateResultValue::Expr(Expr::ObjectExpression(obj_expr))) => {
                        key_value_props_in(obj_expr)
                      },
                      Some(
                        ref value @ (EvaluateResultValue::Host(_) | EvaluateResultValue::Object(_)),
                      ) => {
                        match stylex_evaluator::evaluate::materialize_result_shallow(
                          value,
                          traversal_state,
                        ) {
                          Ok(Some(EvaluateResultValue::Object(object))) => {
                            // A known namespace stays an object even with a non-CSS leaf.
                            let properties = object
                              .entries
                              .iter()
                              .map(|(key, value)| {
                                create_key_value_prop(
                                  b,
                                  key,
                                  materialize_style_value(
                                    Some(value.clone()),
                                    value_path,
                                    traversal_state,
                                  ),
                                )
                              })
                              .collect();
                            key_value_props_of(allocator, create_object_lit(b, properties))
                          },
                          Ok(Some(EvaluateResultValue::Expr(Expr::ObjectExpression(object)))) => {
                            key_value_props_in(object)
                          },
                          Ok(_) => {
                            stylex_macros::stylex_error::mark_panic_plain();
                            stylex_panic!("{}", ILLEGAL_NAMESPACE_VALUE)
                          },
                          Err(error) => stylex_panic!("{}", error),
                        }
                      },
                      // Materialize folded function maps so validation refuses their keys.
                      value => match value
                        .as_ref()
                        .and_then(|value| function_fold_to_object(b, value))
                      {
                        Some(object) => key_value_props_of(allocator, object),
                        None => stylex_panic!("{}", ILLEGAL_NAMESPACE_VALUE),
                      },
                    };

                    insert_namespace(&mut result_value, plain, key_expr, value_to_insert, None);

                    continue;
                  },
                }
              },
              None => {
                return evaluate_with_functions(path, traversal_state, Rc::clone(functions));
              },
            }
          },
        }
      }

      // Object-assignment semantics: `__proto__` is not a namespace (value already evaluated).
      result_value.retain(|key, _| namespace_key_of(key) != Some("__proto__"));
      fns.shift_remove("__proto__");

      // Order namespaces as the object evaluator orders style keys; this decides stylesheet order.
      order_own_map_keys(&mut result_value, namespace_key_of);
      // `@property` rules follow the function map's order, so sort it the same way.
      order_own_map_keys(&mut fns, |key| Some(key.as_str()));

      Box::new(EvaluateResult {
        confident: true,
        deopt: None,
        reason: None,
        value: Some(EvaluateResultValue::Map(result_value)),
        inline_styles: None,
        fns: (!fns.is_empty()).then_some(fns),
      })
    },
    _ => evaluate_with_functions(path, traversal_state, Rc::clone(functions)),
  }
}

fn evaluate_partial_object_recursively<'a>(
  path: &ObjectLit<'a>,
  traversal_state: &mut StateManager<'a>,
  functions: &Rc<FunctionMap<'a>>,
  key_path: Option<Vec<String>>,
) -> Box<EvaluateResult<'a>> {
  let allocator = traversal_state.allocator();
  let b = &AstBuilder::new(allocator);
  let key_path = key_path.unwrap_or_default();
  let mut inline_styles: TInlineStyles<'a> = IndexMap::default();
  let mut obj: Vec<PropOrSpread<'a>> = vec![];

  for prop in &path.properties {
    match prop {
      PropOrSpread::SpreadProperty(spread) => {
        let result =
          evaluate_with_functions(&spread.argument, traversal_state, Rc::clone(functions));
        if !result.confident {
          // Deliberate divergence: upstream drops the reason one frame up for every refusal
          // (`:107-109`); we drop it only here so the caller's non-static message applies.
          // The deopt node is kept for the code frame.
          return Box::new(EvaluateResult::refused(result.deopt, None));
        }
        // `Object.assign(obj, result.value)` upstream (`visitors/parse-stylex-create-arg.js:146`,
        // 0.19.0), via the shared spread/assign helpers.
        let Some(new_props) = result
          .value
          .and_then(|value| spread_own_properties(b, value))
        else {
          // No own properties (number, boolean, callback): refuse.
          stylex_unimplemented!("{}", SPREAD_NOT_SUPPORTED);
        };

        obj = assign_props(obj, new_props);
      },
      PropOrSpread::ObjectProperty(prop) => {
        match expanded_key_value(prop) {
          Some(key_value) => {
            let key_result = evaluate_obj_key(key_value, traversal_state, functions);

            if !key_result.confident {
              return Box::new(EvaluateResult::refused(key_result.deopt, key_result.reason));
            }

            let key = or_refuse_unfolded_key(
              key_result
                .value
                .as_ref()
                .and_then(EvaluateResultValue::as_expr),
            );

            let mut key_str = key_text_of(key, traversal_state, functions);

            if key_str.starts_with("var(") && key_str.ends_with(')') {
              let inner = key_str[4..key_str.len() - 1].to_string();

              // When the `key_path` is not empty, the var(--hash) is a `defineConsts` at-rule
              // placeholder and must be kept intact.
              if key_path.is_empty() {
                key_str = inner;
              }
            }

            let value_path = &key_value.value;
            match normalize_expr(value_path) {
              Expr::ObjectExpression(object) => {
                let mut key_path = key_path.clone();

                key_path.push(key_str.clone());

                let result = evaluate_partial_object_recursively(
                  object,
                  traversal_state,
                  functions,
                  Some(key_path.clone()),
                );

                if !result.confident {
                  return Box::new(EvaluateResult::refused(result.deopt, result.reason));
                }

                let result = *result;
                let new_prop = create_key_value_prop(
                  b,
                  &key_str,
                  materialize_style_value(result.value, value_path, traversal_state),
                );
                obj.push(new_prop);

                inline_styles.extend(result.inline_styles.into_iter().flatten());
              },
              _ => {
                let result =
                  evaluate_with_functions(value_path, traversal_state, Rc::clone(functions));

                if !result.confident {
                  let mut full_key_path = key_path.clone();

                  full_key_path.push(key_str.clone());

                  let var_name = if !key_path.is_empty() {
                    let mut key_path = key_path.clone();

                    key_path.push(key_str.clone());

                    format!("--x-{}", create_hash(&key_path.join("_")))
                  } else {
                    format!("--x-{}", key_str)
                  };

                  let new_prop = create_key_value_prop(
                    b,
                    &key_str,
                    create_string_expr(b, &format!("var({})", var_name)),
                  );
                  obj.push(new_prop);

                  let prop_name = full_key_path
                    .iter()
                    .find(|&k| !is_pseudo_selector(k) && !k.starts_with('@') && k != "default")
                    .unwrap_or(&key_str)
                    .clone();

                  let unit = if get_time_units().contains(prop_name.as_str())
                    || LENGTH_UNITS.contains(prop_name.as_str())
                  {
                    get_number_suffix(prop_name.as_str())
                  } else {
                    ""
                  };

                  let value_copy = || clone_keep(value_path, allocator);
                  let inline_style_expression = if !unit.is_empty() {
                    let val_ident = || create_ident_expr(b, "val");
                    Expr::CallExpression(ArenaBox::new_in(
                      create_call_expr(
                        b,
                        create_arrow_expression_with_params(
                          b,
                          vec![create_binding_ident(b, "val")],
                          create_cond_expr(
                            b,
                            create_bin_expr(
                              b,
                              BinaryOperator::StrictEquality,
                              Expr::new_unary_expression(
                                DUMMY_SP,
                                UnaryOperator::Typeof,
                                val_ident(),
                                b,
                              ),
                              create_string_expr(b, "number"),
                            ),
                            create_bin_expr(
                              b,
                              BinaryOperator::Addition,
                              val_ident(),
                              create_string_expr(b, unit),
                            ),
                            create_cond_expr(
                              b,
                              create_bin_expr(
                                b,
                                BinaryOperator::Inequality,
                                val_ident(),
                                create_null_expr(b),
                              ),
                              val_ident(),
                              create_ident_expr(b, "undefined"),
                            ),
                          ),
                        ),
                        vec![create_expr_or_spread(value_copy())],
                      ),
                      &allocator,
                    ))
                  } else {
                    create_cond_expr(
                      b,
                      create_bin_expr(
                        b,
                        BinaryOperator::Inequality,
                        value_copy(),
                        create_null_expr(b),
                      ),
                      value_copy(),
                      create_ident_expr(b, "undefined"),
                    )
                  };

                  let mut key_path = key_path.clone();

                  key_path.push(key_str.clone());

                  inline_styles.insert(
                    var_name,
                    Box::new(InlineStyle {
                      path: key_path,
                      original_expression: alloc_keep(value_path, allocator),
                      expression: allocator.alloc(inline_style_expression),
                    }),
                  );
                } else {
                  let result = *result;
                  let new_prop = create_key_value_prop(
                    b,
                    &key_str,
                    materialize_style_value(result.value, value_path, traversal_state),
                  );
                  obj.push(new_prop);
                }
              },
            }
          },
          // Methods, getters, setters and assignment props are refused.
          None => return Box::new(EvaluateResult::refused(None, None)),
        }
      },
    }
  }

  Box::new(EvaluateResult {
    confident: true,
    deopt: None,
    reason: None,
    value: Some(EvaluateResultValue::Expr(
      allocator.alloc(create_object_expression(b, obj)),
    )),
    inline_styles: Some(inline_styles),
    fns: None,
  })
}
