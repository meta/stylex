use std::{borrow::Borrow, rc::Rc, sync::Arc};

mod binding;
mod builtin_value;
mod cache;
mod enumerable_values;
mod iterable_values;
mod member_observer;
mod primitive;
mod text_boundary;
mod truthiness;
pub use member_observer::{MemberReadObserver, with_member_read_observer};
mod callback_failure;
mod deopt;
#[path = "engine_free.rs"]
mod engine_fold;
mod function_scope;
mod helpers;
pub use function_scope::{evaluate_function_in_scope, evaluate_function_in_scope_observed};
mod shallow_boundary;
pub use shallow_boundary::materialize_result_shallow;
mod heap_values;
mod host_chain;
mod host_dispatch;
mod host_effects;
mod host_operators;
mod host_values;
pub use host_values::{host_primitive_expr, materialize_result};
mod native_call;
mod nodes;
pub(crate) mod plain_fold;
pub use plain_fold::fold_plain_object;
mod rebuild;

pub(crate) use cache::{Memoized, evaluate_cached, folded_once};
pub(crate) use deopt::{deopt, deopt_at_declaration};
pub use engine_fold::prints_a_check;
pub use helpers::evaluate_result_is_nullish;
use helpers::*;
pub(crate) use nodes::binary_expression::{Bin, binary_expr_to_num_or_str};
pub use nodes::object_expression::spread_own_properties;

use rebuild::resolve_env_entry_to_result;
pub(crate) use rebuild::{array_element_expr, evaluate_result_as_expr, fold_placeholder_function};
pub use rebuild::{evaluate_result_vec_to_array_expr, function_fold_to_object};

use log::{debug, warn};
use rustc_hash::FxHashMap;
use stylex_macros::deopt_unsupported;
use stylex_oxc_ast::{
  AstBuilder, Atom, Id, IdentLike, alloc_keep,
  allocator::{Allocator, GetAllocator},
  ast::{
    Argument, ArrayExpression as ArrayLit, ArrayExpressionElement, CallExpression as CallExpr,
    Expression as Expr, IdentifierReference as Ident,
    ImportDeclarationSpecifier as ImportSpecifier, MemberExpression as MemberExpr,
    ModuleExportName, ObjectExpression as ObjectLit, ObjectProperty,
    ObjectPropertyKind as PropOrSpread,
  },
  clone_keep,
  ctxt::is_dummy,
  owned_id,
  span::{GetSpan, Span},
};
use stylex_utils::collections::FxIndexMap as IndexMap;

use crate::convertors::expr_to_num;
use crate::{evaluate_result::EvaluateResult, state::EvaluationState};
use stylex_ast::ast::convertors::{
  create_big_int_expr, create_bool_expr, create_number_expr, create_string_expr, is_js_undefined,
  key_value_name, normalize_expr,
};
use stylex_ast::ast::factories::{
  arena_box, create_array_element, create_array_expression, create_ident_key_value_prop,
  create_invalid_expr, create_object_expression, create_object_lit,
};
use stylex_ast::ast::objects::{assign_props, order_own_keys, remove_duplicates};
use stylex_ast::ast::views::{
  MemberProp, Prop, PropName, as_key_value, member_prop, prop_name, prop_of,
};
use stylex_constants::constants::{
  evaluation_errors::{
    CONCATENATION, IMPORT_FILE_EVAL_ERROR, IMPORT_PATH_RESOLUTION_ERROR, NON_CONSTANT,
    NUMERIC_CONVERSION, OBJECT_METHOD, PATH_WITHOUT_NODE, SPREAD_ELEMENT, UNEXPECTED_MEMBER_LOOKUP,
    USED_BEFORE_DECLARATION, grown_string_too_large, unfoldable_call, unsupported_expression,
    unsupported_operator,
  },
  messages::{
    ARGUMENT_NOT_EXPRESSION, EXPECTED_CSS_VAR, EXPRESSION_IS_NOT_A_STRING,
    ILLEGAL_PROP_ARRAY_VALUE, ILLEGAL_PROP_VALUE, KEY_HAS_NO_NAME, MEMBER_NOT_RESOLVED,
    NULLISH_TO_OBJECT, OBJECT_KEY_MUST_BE_IDENT, PROPERTY_NOT_FOUND, SPREAD_PROPERTIES_UNREADABLE,
    THEME_IMPORT_KEY_AS_OBJECT_KEY, VALUE_MUST_BE_LITERAL,
  },
};
use stylex_enums::{
  import_path_resolution::ImportPathResolution, misc::BinaryExprType,
  value_with_default::ValueWithDefault,
};
use stylex_js::coercions;
use stylex_js::coercions::{global_identifier_to_value, is_global_spelled_as_an_identifier};
use stylex_js::helpers::{
  get_callee_name, get_method_name, is_a_valid_callee_name, is_id_prop, is_mutating_object_method,
  is_mutation_expr, is_valid_callee_method,
};
use stylex_state::resolution::lookup::get_var_decl_parts_by_ident;
use stylex_state::{
  evaluate_result_value::EvaluateResultValue,
  functions::{FunctionConfig, FunctionConfigType, FunctionMap, FunctionType},
  seen_value::{SeenKey, SeenValue},
  state_manager::StateManager,
  theme_ref::ThemeRef,
};
use stylex_structures::named_import_source::ImportSources;
use stylex_utils::string::utf16_length;
use stylex_utils::{hash::stable_hash_unspanned, node_kind::get_expr_node_kind};

use crate::check_declaration::check_ident_declaration;

/// `expr`, moved into the arena, as a value.
#[inline]
pub(crate) fn expr_value<'a>(allocator: &'a Allocator, expr: Expr<'a>) -> EvaluateResultValue<'a> {
  EvaluateResultValue::Expr(allocator.alloc(expr))
}

/// A clone of `expr` in the arena (contexts kept), as a value.
#[inline]
pub(crate) fn kept_expr_value<'a>(
  allocator: &'a Allocator,
  expr: &Expr<'a>,
) -> EvaluateResultValue<'a> {
  EvaluateResultValue::Expr(alloc_keep(expr, allocator))
}

/// A member expression that is not an optional link, which is what SWC's `Expr::Member` matched.
/// SWC wrapped an optional link (`a?.b`) in an `OptChainExpr` of its own; oxc marks the link
/// `optional`, so code that matched `Expr::Member` matches this.
#[inline]
pub(crate) fn as_plain_member<'b, 'a>(expr: &'b Expr<'a>) -> Option<&'b MemberExpr<'a>> {
  expr
    .as_member_expression()
    .filter(|member| !member.optional())
}

/// The node kind a refusal names, with SWC's `OptChainExpr` names for the optional links oxc
/// keeps on member and call expressions.
pub(crate) fn node_kind(expr: &Expr<'_>) -> &'static str {
  match expr {
    Expr::CallExpression(call) if call.optional => "OptionalCallExpression",
    expr
      if expr
        .as_member_expression()
        .is_some_and(MemberExpr::optional) =>
    {
      "OptionalMemberExpression"
    },
    expr => get_expr_node_kind(expr),
  }
}

pub fn evaluate_obj_key<'a>(
  prop_kv: &ObjectProperty<'a>,
  state: &mut StateManager<'a>,
  functions: &FunctionMap<'a>,
) -> EvaluateResult<'a> {
  let b = AstBuilder::new(state.allocator());
  let allocator = state.allocator();

  let key = match prop_name(prop_kv) {
    PropName::Ident(ident) => create_string_expr(&b, &ident.name),
    PropName::Computed(computed) => {
      let computed_result = evaluate(computed, state, functions);

      if !computed_result.confident {
        return EvaluateResult::refused(computed_result.deopt, computed_result.reason);
      }

      let Some(value) = computed_result
        .value
        .as_ref()
        .and_then(|value| evaluate_result_as_expr(&b, value))
      else {
        return EvaluateResult::refused(
          Some(alloc_keep(computed, allocator)),
          Some(KEY_HAS_NO_NAME.to_string()),
        );
      };

      value
    },

    PropName::Str(strng) => Expr::StringLiteral(arena_box(&b, clone_keep(strng, allocator))),
    PropName::Num(num) => create_number_expr(&b, num.value),
    PropName::BigInt(big_int) => create_big_int_expr(&b, big_int.value.as_str()),
    PropName::PrivateName(_) => {
      return EvaluateResult::refused(None, Some(KEY_HAS_NO_NAME.to_string()));
    },
  };

  let key_expr = match coercions::to_js_string(&key) {
    Some(ref text) => create_string_expr(&b, text),
    None => {
      return EvaluateResult::refused(
        Some(allocator.alloc(key)),
        Some(KEY_HAS_NO_NAME.to_string()),
      );
    },
  };

  EvaluateResult {
    confident: true,
    deopt: None,
    reason: None,
    value: Some(expr_value(allocator, key_expr)),
    inline_styles: None,
    fns: None,
  }
}

/// Folds `path` with a function map the caller owns.
pub fn evaluate<'a>(
  path: &Expr<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> Box<EvaluateResult<'a>> {
  evaluate_with_functions(path, traversal_state, Rc::new(fns.clone()))
}

/// Folds `path` with a function map that is already shared.
pub fn evaluate_with_functions<'a>(
  path: &Expr<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: Rc<FunctionMap<'a>>,
) -> Box<EvaluateResult<'a>> {
  let input_bytes = traversal_state.input_source_file.as_ref().map_or_else(
    || path.span().end.saturating_sub(path.span().start) as usize,
    |source| source.src.len(),
  );
  stylex_js::native::with_evaluation_sized(input_bytes, || {
    stylex_js::native::set_result_depth_limit(traversal_state.evaluation_ceiling());
    evaluate_with_functions_inner(path, traversal_state, fns)
  })
}
/// What [`evaluate_cached`] answers for a literal under a fresh state, without making one: the
/// same budget scope, result limits, charge and value. `None` for anything else, and when the
/// charge would fail, so the full path runs and refuses exactly as before.
fn literal_fold<'a>(
  path: &Expr<'a>,
  traversal_state: &mut StateManager<'a>,
) -> Option<EvaluateResultValue<'a>> {
  let normalized = normalize_expr(path);
  if !matches!(
    normalized,
    Expr::StringLiteral(_)
      | Expr::NumericLiteral(_)
      | Expr::BooleanLiteral(_)
      | Expr::NullLiteral(_)
  ) {
    return None;
  }
  let bytes = traversal_state.input_source_file.as_ref().map_or_else(
    || path.span().end.saturating_sub(path.span().start) as usize,
    |source| source.src.len(),
  );
  let allocator = traversal_state.allocator();
  stylex_js::native::with_evaluation_sized(bytes, || {
    if traversal_state.evaluation_depth == 0 {
      traversal_state.depth_refused = false;
      stylex_js::native::set_result_limits(
        traversal_state.character_ceiling(),
        traversal_state.entry_ceiling(),
      );
    }
    if stylex_js::native::budget_exhausted() || !stylex_js::native::can_charge_work(1) {
      return None;
    }
    stylex_js::native::charge_work(1)?;
    Some(kept_expr_value(allocator, normalized))
  })
}

fn evaluate_with_functions_inner<'a>(
  path: &Expr<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: Rc<FunctionMap<'a>>,
) -> Box<EvaluateResult<'a>> {
  traversal_state.keep_evaluation_functions(Rc::clone(&fns));
  if let Some(value) = literal_fold(path, traversal_state) {
    traversal_state.replay_queued_evaluation_effects();
    return Box::new(EvaluateResult {
      confident: true,
      value: Some(value),
      deopt: None,
      reason: None,
      inline_styles: None,
      fns: None,
    });
  }
  fold_with_fresh_state(path, traversal_state, fns)
}

/// [`evaluate_with_functions`]'s fold under a fresh evaluation state.
fn fold_with_fresh_state<'a>(
  path: &Expr<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: Rc<FunctionMap<'a>>,
) -> Box<EvaluateResult<'a>> {
  let mut state = Box::new(EvaluationState::with_functions(
    Rc::clone(&fns),
    traversal_state.allocator(),
  ));

  let mut value = evaluate_cached(path, &mut state, traversal_state, &fns);
  traversal_state.replay_queued_evaluation_effects();

  if !state.confident {
    value = None;
  }

  Box::new(EvaluateResult {
    confident: state.confident,
    value,
    deopt: state.deopt_path,
    reason: state.deopt_reason,
    inline_styles: None,
    fns: None,
  })
}

fn _evaluate<'a>(
  path: &Expr<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> Option<EvaluateResultValue<'a>> {
  if !state.confident {
    return None;
  }

  // The original `path` is kept beside it: a diagnostic must point at what the author wrote.
  let normalized_path = normalize_expr(path);

  if is_mutation_expr(normalized_path) {
    return deopt(path, state, NON_CONSTANT);
  }

  let result: Option<EvaluateResultValue<'a>> = match normalized_path {
    Expr::ArrowFunctionExpression(arrow) => {
      nodes::arrow_function::evaluate(arrow, normalized_path, state)
    },

    Expr::Identifier(ident) if binding::spells_the_env_import(ident, state, traversal_state) => {
      None
    },
    Expr::Identifier(ident) => nodes::identifier::evaluate(ident, state),
    Expr::TSSatisfiesExpression(ts_satisfaies) => {
      nodes::typescript_expression::evaluate(&ts_satisfaies.expression, state, traversal_state, fns)
    },
    Expr::TSAsExpression(ts_as) => {
      nodes::typescript_expression::evaluate(&ts_as.expression, state, traversal_state, fns)
    },
    Expr::TSNonNullExpression(ts_non_null) => {
      nodes::typescript_expression::evaluate(&ts_non_null.expression, state, traversal_state, fns)
    },
    Expr::TSTypeAssertion(ts_type) => {
      nodes::typescript_expression::evaluate(&ts_type.expression, state, traversal_state, fns)
    },
    Expr::TSInstantiationExpression(ts_instantiation) => nodes::typescript_expression::evaluate(
      &ts_instantiation.expression,
      state,
      traversal_state,
      fns,
    ),
    Expr::SequenceExpression(sec) => {
      nodes::sequence_expression::evaluate(sec, state, traversal_state, fns)
    },

    Expr::BigIntLiteral(_) => {
      return deopt(
        normalized_path,
        state,
        &unsupported_expression("BigIntLiteral"),
      );
    },

    Expr::RegExpLiteral(_) => {
      return deopt(
        normalized_path,
        state,
        &unsupported_expression("RegExpLiteral"),
      );
    },
    Expr::StringLiteral(_)
    | Expr::NumericLiteral(_)
    | Expr::BooleanLiteral(_)
    | Expr::NullLiteral(_) => nodes::literal::evaluate(normalized_path, state),
    Expr::TemplateLiteral(tpl) => nodes::template_literal::evaluate_quasis(
      normalized_path,
      &tpl.expressions,
      &tpl.quasis,
      state,
      traversal_state,
      fns,
    ),
    Expr::TaggedTemplateExpression(_tagged_tpl) => {
      deopt_unsupported!(
        deopt,
        normalized_path,
        state,
        &unsupported_expression("TaggedTemplateExpression")
      )
      // TODO: Uncomment this for implementation of TaggedTpl
      // nodes::template_literal::evaluate_quasis(
      //   &Expr::TaggedTpl(_tagged_tpl.clone()),
      //   &_tagged_tpl.tpl.quasis,
      //   state,
      // )
    },
    Expr::ConditionalExpression(cond) => {
      nodes::conditional_expression::evaluate(cond, normalized_path, state, traversal_state, fns)
    },
    // An optional link is SWC's `OptChainExpr` over a member expression.
    member @ (Expr::StaticMemberExpression(_)
    | Expr::ComputedMemberExpression(_)
    | Expr::PrivateFieldExpression(_)) => match member.as_member_expression() {
      Some(member_expr) if member_expr.optional() => {
        nodes::optional_chain::evaluate_link(member_expr, member, state, traversal_state, fns)
      },
      Some(member_expr) => {
        nodes::member_expression::evaluate(member_expr, member, state, traversal_state, fns)
      },
      None => None,
    },
    Expr::UnaryExpression(unary) => {
      nodes::unary_expression::evaluate(unary, state, traversal_state, fns)
    },
    Expr::ArrayExpression(arr_path) => {
      nodes::array_expression::evaluate(arr_path, state, traversal_state)
    },
    Expr::ObjectExpression(obj_path) => {
      nodes::object_expression::evaluate(obj_path, normalized_path, state, traversal_state, fns)
    },
    Expr::BinaryExpression(_) | Expr::LogicalExpression(_) => match Bin::of(normalized_path) {
      Some(bin) => nodes::binary_expression::evaluate(bin, state, traversal_state, fns),
      None => None,
    },
    // An optional call is SWC's `OptChainExpr` over a call, which it refused.
    Expr::CallExpression(call) if call.optional => {
      return deopt(
        normalized_path,
        state,
        &unsupported_expression("OptionalCallExpression"),
      );
    },
    Expr::CallExpression(call) => {
      nodes::call_expression::evaluate(call, normalized_path, state, traversal_state, fns)
    },
    Expr::AwaitExpression(await_expr) => {
      nodes::await_expression::evaluate(await_expr, state, traversal_state, fns)
    },
    Expr::ChainExpression(opt_chain) => {
      nodes::optional_chain::evaluate(opt_chain, normalized_path, state, traversal_state, fns)
    },
    _ => {
      let kind = node_kind(normalized_path);

      warn!(
        "Unsupported type of expression: {kind}. For additional details, please recompile using debug mode."
      );

      debug!("Unsupported type of expression: {:?}", normalized_path);

      return deopt(normalized_path, state, &unsupported_expression(kind));
    },
  };

  if result.is_none()
    && let Expr::Identifier(ident) = normalized_path
  {
    return binding::resolve_reference(ident, path, normalized_path, state, traversal_state, fns);
  }

  if result.is_none() {
    return deopt(
      normalized_path,
      state,
      &unsupported_expression(node_kind(normalized_path)),
    );
  }

  result
}

#[cfg(test)]
#[path = "tests/source_evaluation.rs"]
pub(crate) mod source_evaluation;

#[cfg(test)]
#[path = "tests/literal_fold_tests.rs"]
mod literal_fold_tests;

#[cfg(test)]
#[path = "tests/typescript_expression_tests.rs"]
mod typescript_expression_tests;

#[cfg(test)]
#[path = "tests/own_arrow_tests.rs"]
mod own_arrow_tests;

#[cfg(test)]
#[path = "tests/injected_function_map_tests.rs"]
mod injected_function_map_tests;

#[cfg(test)]
#[path = "tests/folded_function_callee_tests.rs"]
mod folded_function_callee_tests;

#[cfg(test)]
#[path = "tests/folded_member_read_tests.rs"]
mod folded_member_read_tests;

#[cfg(test)]
#[path = "tests/carried_value_tests.rs"]
mod carried_value_tests;

#[cfg(test)]
#[path = "tests/callback_parameter_tests.rs"]
mod callback_parameter_tests;

#[cfg(test)]
#[path = "tests/group_in_the_engine_tests.rs"]
mod group_in_the_engine_tests;

#[cfg(test)]
#[path = "tests/amplified_call_tests.rs"]
mod amplified_call_tests;

#[cfg(test)]
#[path = "tests/declined_call_dispatch_tests.rs"]
mod declined_call_dispatch_tests;

#[cfg(test)]
#[path = "tests/concatenation_chain_tests.rs"]
mod concatenation_chain_tests;

#[cfg(test)]
#[path = "tests/addend_reduction_tests.rs"]
mod addend_reduction_tests;

#[cfg(test)]
#[path = "tests/engine_stylex_function_tests.rs"]
mod engine_stylex_function_tests;

#[cfg(test)]
#[path = "tests/object_statics_over_a_declined_receiver_tests.rs"]
mod object_statics_over_a_declined_receiver_tests;

#[cfg(test)]
#[path = "tests/array_hole_tests.rs"]
mod array_hole_tests;

#[cfg(test)]
#[path = "tests/member_length_tests.rs"]
mod member_length_tests;

#[cfg(test)]
#[path = "tests/array_index_tests.rs"]
mod array_index_tests;

#[cfg(test)]
#[path = "tests/unsupported_shape_tests.rs"]
mod unsupported_shape_tests;

#[cfg(test)]
#[path = "tests/callee_shape_dispatch_tests.rs"]
mod callee_shape_dispatch_tests;

#[cfg(test)]
#[path = "tests/native_builtin_conformance.rs"]
mod native_builtin_conformance;

#[cfg(test)]
#[path = "tests/function_fold_object_tests.rs"]
mod function_fold_object_tests;

#[cfg(test)]
#[path = "tests/applied_global_tests.rs"]
mod applied_global_tests;

#[cfg(test)]
#[path = "tests/fall_through_tests.rs"]
mod fall_through_tests;

#[cfg(test)]
#[path = "tests/short_circuited_walk_tests.rs"]
mod short_circuited_walk_tests;

#[cfg(test)]
#[path = "tests/amplification_reading_tests.rs"]
mod amplification_reading_tests;

#[cfg(test)]
#[path = "tests/declined_call_receiver_tests.rs"]
mod declined_call_receiver_tests;

#[cfg(test)]
#[path = "tests/guarded_walk_tests.rs"]
mod guarded_walk_tests;

#[cfg(test)]
#[path = "tests/folded_answer_tests.rs"]
mod folded_answer_tests;

#[cfg(test)]
#[path = "tests/evaluated_array_form_tests.rs"]
mod evaluated_array_form_tests;

#[cfg(test)]
#[path = "tests/reported_message_tests.rs"]
mod reported_message_tests;

pub(crate) use callback_failure::with_isolated_causal_failures;
