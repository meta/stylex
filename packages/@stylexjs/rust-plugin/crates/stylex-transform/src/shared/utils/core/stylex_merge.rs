use std::rc::Rc;

use stylex_ast::ast::convertors::{convert_lit_to_string, key_value_name, normalize_expr};

use stylex_oxc_ast::{
  AstBuilder,
  allocator::TakeIn,
  ast::{
    Argument, ArrayExpressionElement, CallExpression as CallExpr, Expression as Expr,
    IdentifierReference, JSXAttributeItem, JSXAttributeValue, LogicalOperator,
    ObjectExpression as ObjectLit, ObjectPropertyKind as PropOrSpread,
  },
  visit::{Visit, VisitMut, walk_mut},
};

use crate::{
  ast_ext::BuilderExt,
  shared::{
    enums::data_structures::fn_result::FnResult,
    transformers::stylex_default_marker,
    utils::core::{
      make_string_expression::make_string_expression,
      member_expression::MemberTransform,
      parse_nullable_style::{ResolvedArg, StyleObject, parse_nullable_style},
    },
  },
};
use stylex_ast::ast::factories::{create_jsx_attr, create_jsx_attr_or_spread, create_string_lit};
use stylex_ast::ast::views::{PropName, as_key_value, prop_name};
use stylex_constants::constants::{api_names::STYLEX_DEFAULT_MARKER, common::COMPILED_KEY};
use stylex_enums::style_vars_to_keep::NonNullProps;
use stylex_state::{
  functions::{FunctionConfigType, FunctionMap},
  state_manager::{ImportKind, StateManager},
};

/// Lifts an expression into a module-scoped `const` and returns a reference to it.
pub(crate) type HoistExpression<'a> =
  fn(Expr<'a>, &mut StateManager<'a>) -> IdentifierReference<'a>;

/// The expression an argument or array element is read as: SWC read `ExprOrSpread::expr`, so a
/// spread is read by its argument.
fn argument_expr<'b, 'a>(argument: &'b Argument<'a>) -> &'b Expr<'a> {
  match argument {
    Argument::SpreadElement(spread) => &spread.argument,
    argument => argument.to_expression(),
  }
}

/// Merges the arguments of a `stylex.props`-family call into one value.
///
/// The caller supplies `hoist_expression`, which lifts an expression into a
/// module-scoped `const` and returns a reference to it. On a bail-out the call's arguments
/// may be rewritten in place (hoisted compiled objects), and `None` is returned.
pub(crate) fn stylex_merge<'a>(
  call: &mut CallExpr<'a>,
  transform: fn(&[ResolvedArg<'a>]) -> FnResult,
  hoist_expression: HoistExpression<'a>,
  flatten_array_arguments: bool,
  state: &mut StateManager<'a>,
) -> Option<Expr<'a>> {
  let b = &AstBuilder::new(state.allocator());
  let mut bail_out = false;
  let mut conditional = 0;
  let mut current_index = -1;
  let mut bail_out_index = None;

  let mut evaluate_path_fn_config = FunctionMap {
    disable_imports: true,
    ..FunctionMap::default()
  };

  let marker_values = stylex_default_marker::shared_default_marker_values(state);

  if let Some(set) = state.get_stylex_api_import(ImportKind::DefaultMarker)
    && !set.is_empty()
  {
    for name in set {
      evaluate_path_fn_config.identifiers.insert(
        name.clone(),
        Box::new(FunctionConfigType::IndexMap(Rc::clone(&marker_values))),
      );
    }
  }

  for name in state.stylex_imports() {
    evaluate_path_fn_config
      .member_expressions
      .entry(name.clone())
      .or_default()
      .insert(
        STYLEX_DEFAULT_MARKER.into(),
        Box::new(FunctionConfigType::IndexMap(Rc::clone(&marker_values))),
      );
  }

  state.apply_stylex_env(&mut evaluate_path_fn_config);

  // Shared: the evaluator hands this map to every callback.
  let evaluate_path_fn_config = Rc::new(evaluate_path_fn_config);

  // Read through parentheses: `stylex.props(([a, b]))`, `stylex.props((styles.root))`.
  let mut args_path: Vec<&Expr<'a>> = Vec::with_capacity(call.arguments.len());
  for arg in &call.arguments {
    let arg = argument_expr(arg);
    match normalize_expr(arg) {
      Expr::ArrayExpression(array) if flatten_array_arguments => {
        args_path.extend(array.elements.iter().filter_map(|element| match element {
          ArrayExpressionElement::Elision(_) => None,
          ArrayExpressionElement::SpreadElement(spread) => Some(&spread.argument),
          element => Some(element.to_expression()),
        }))
      },
      _ => args_path.push(arg),
    }
  }
  let mut resolved_args = Vec::with_capacity(args_path.len());

  for arg_path in args_path.iter() {
    current_index += 1;

    let arg = normalize_expr(arg_path);
    let is_member = arg
      .as_member_expression()
      .is_some_and(|member| !matches!(member.object(), Expr::Super(_)));

    match &arg {
      Expr::ObjectExpression(_) | Expr::Identifier(_) | Expr::CallExpression(_) => {
        let resolved = parse_nullable_style(arg, state, &evaluate_path_fn_config);
        let is_unreadable = resolved == StyleObject::Other;

        if is_unreadable {
          bail_out_index = Some(current_index);
          bail_out = true;
        }

        // Objects and idents merge; calls never do.
        let merges = matches!(arg, Expr::ObjectExpression(_) | Expr::Identifier(_));

        if merges {
          resolved_args.push(ResolvedArg::style_object(resolved));
        }
      },
      _ if is_member => {
        let resolved = parse_nullable_style(arg, state, &evaluate_path_fn_config);
        let is_unreadable = resolved == StyleObject::Other;

        if is_unreadable {
          bail_out_index = Some(current_index);
          bail_out = true;
        }

        // Members merge unless just kept for the runtime.
        if !is_unreadable {
          resolved_args.push(ResolvedArg::style_object(resolved));
        }
      },
      Expr::ConditionalExpression(cond) => {
        let primary = parse_nullable_style(&cond.consequent, state, &evaluate_path_fn_config);
        let fallback = parse_nullable_style(&cond.alternate, state, &evaluate_path_fn_config);

        if primary.eq(&StyleObject::Other) || fallback.eq(&StyleObject::Other) {
          bail_out_index = Some(current_index);
          bail_out = true;
        } else {
          resolved_args.push(ResolvedArg::conditional(
            stylex_oxc_ast::alloc_keep(&cond.test, state.allocator()),
            Some(primary),
            Some(fallback),
          ));

          conditional += 1;
        }
      },
      // SWC held `&&` (and every other binary operator) as a `BinExpr`.
      Expr::LogicalExpression(logical) => {
        if logical.operator != LogicalOperator::And {
          bail_out_index = Some(current_index);
          bail_out = true;
        } else {
          let left_resolved = parse_nullable_style(&logical.left, state, &evaluate_path_fn_config);
          let right_resolved =
            parse_nullable_style(&logical.right, state, &evaluate_path_fn_config);

          if !left_resolved.eq(&StyleObject::Other) || right_resolved.eq(&StyleObject::Other) {
            bail_out_index = Some(current_index);
            bail_out = true;
          } else {
            resolved_args.push(ResolvedArg::conditional(
              stylex_oxc_ast::alloc_keep(&logical.left, state.allocator()),
              Some(right_resolved),
              None,
            ));

            conditional += 1;
          }
        }
      },
      _ => {
        bail_out_index = Some(current_index);
        bail_out = true;
      },
    }

    if conditional > 4 {
      bail_out = true;
    }

    if bail_out {
      // Stop at the first bail: the bail path re-walks all `call.args` with `MemberTransform`.
      break;
    }
  }

  if !state.enable_inlined_conditional_merge() && conditional > 0 {
    bail_out = true;
  }

  if bail_out {
    let mut non_null_props: NonNullProps = NonNullProps::Vec(vec![]);
    let mut index = -1;

    for arg_path in call.arguments.iter_mut() {
      index += 1;

      let mut member_transform = MemberTransform {
        index,
        bail_out_index,
        non_null_props,
        state: &mut *state,
        functions: &evaluate_path_fn_config,
      };

      member_transform.visit_expression(argument_expr(arg_path));

      index = member_transform.index;
      bail_out_index = member_transform.bail_out_index;
      non_null_props = member_transform.non_null_props;

      // Hoist inline compiled-style objects to module scope for a stable reference. Separate from
      // the member walk above, which must not descend into nested members.
      let mut object_hoister = CompiledStyleObjectHoister {
        state: &mut *state,
        hoist_expression,
      };
      match arg_path {
        Argument::SpreadElement(spread) => object_hoister.visit_expression(&mut spread.argument),
        argument => object_hoister.visit_expression(argument.to_expression_mut()),
      }
    }
  } else {
    let string_expression = make_string_expression(b, &resolved_args, transform);

    if let Expr::ObjectExpression(string_expression) = &string_expression
      && state.has_jsx_spread_call(call)
      && !string_expression.properties.is_empty()
    {
      let jsx_attr_expressions = string_expression
        .properties
        .iter()
        .map(|prop| static_jsx_attr_from_prop(b, prop).map(|attr| &*state.allocator().alloc(attr)))
        .collect::<Option<Vec<_>>>();

      if let Some(jsx_attr_expressions) = jsx_attr_expressions {
        state.set_jsx_spread_replacement(call, jsx_attr_expressions);

        return None; // Early return to skip normal object creation
      }
    }

    return Some(string_expression);
  }

  None
}

/// The JSX attribute a non-conditional compiled property spells; only literal values qualify.
fn static_jsx_attr_from_prop<'a>(
  b: &AstBuilder<'a>,
  prop: &PropOrSpread<'a>,
) -> Option<JSXAttributeItem<'a>> {
  as_key_value(prop).and_then(|key_value| {
    convert_lit_to_string(&key_value.value).map(|value| {
      create_jsx_attr_or_spread(
        b,
        create_jsx_attr(
          b,
          key_value_name(key_value).as_ref(),
          JSXAttributeValue::StringLiteral(b.alloc(create_string_lit(b, &value))),
        ),
      )
    })
  })
}

/// Hoists inline `$$css: true` objects out of a `stylex.props(...)` argument into module `const`s.
struct CompiledStyleObjectHoister<'s, 'a> {
  state: &'s mut StateManager<'a>,
  hoist_expression: HoistExpression<'a>,
}

impl<'a> VisitMut<'a> for CompiledStyleObjectHoister<'_, 'a> {
  fn visit_expression(&mut self, expr: &mut Expr<'a>) {
    walk_mut::walk_expression(self, expr);

    if let Expr::ObjectExpression(object) = expr
      && object_has_css_marker(object)
    {
      // The emitter finds a logged replacement by the tag in its node's id, where SWC's
      // emitter found it by slot: the reference now in the slot takes the tag over.
      let id = expr.node_id();
      let object = expr.take_in(&self.state.allocator());
      if crate::EmitLog::is_tag(id) {
        object.set_node_id(stylex_oxc_ast::syntax::node::NodeId::DUMMY);
      }
      let ident = (self.hoist_expression)(object, self.state);
      *expr = Expr::Identifier(stylex_oxc_ast::allocator::Box::new_in(
        ident,
        &self.state.allocator(),
      ));
      if crate::EmitLog::is_tag(id) {
        expr.set_node_id(id);
      }
    }
  }
}

/// Whether an object literal carries `$$css: true`.
fn object_has_css_marker(object: &ObjectLit<'_>) -> bool {
  let mut compiled = false;
  for property in &object.properties {
    let Some(property) = as_key_value(property) else {
      return false;
    };
    let key = match prop_name(property) {
      PropName::Ident(key) => key.name.as_str(),
      PropName::Str(key) => match key.value.as_str() {
        Some(key) => key,
        None => return false,
      },
      _ => return false,
    };
    if key == COMPILED_KEY {
      compiled = matches!(&property.value, Expr::BooleanLiteral(value) if value.value)
        || matches!(&property.value, Expr::StringLiteral(_));
      if !compiled {
        return false;
      }
    } else if !matches!(
      &property.value,
      Expr::StringLiteral(_) | Expr::NullLiteral(_)
    ) {
      // References local scope, so it can't be hoisted.
      return false;
    }
  }
  compiled
}

#[cfg(test)]
#[path = "tests/stylex_merge_tests.rs"]
mod tests;
