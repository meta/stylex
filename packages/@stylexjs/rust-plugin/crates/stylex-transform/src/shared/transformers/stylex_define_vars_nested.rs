use crate::ast_ext::ExprExt;
use indexmap::IndexMap;
use stylex_macros::stylex_panic;
use stylex_nested_config::nested::{flatten_nested_vars_config, object_lit_to_nested_vars_config};

use crate::shared::{
  transformers::stylex_define_vars::stylex_define_vars,
  utils::core::stylex_nested_utils::{
    UnflattenedCompiledStylesValue, expr_map_to_evaluate_result, unflatten_object,
  },
};
use stylex_constants::constants::messages::VALUES_MUST_BE_OBJECT;
use stylex_state::{
  evaluate_result_value::EvaluateResultValue, state_manager::StateManager,
  types::InjectableStylesMap,
};

pub(crate) fn stylex_define_vars_nested<'a>(
  nested_variables: &EvaluateResultValue<'a>,
  state: &mut StateManager<'a>,
) -> (
  IndexMap<String, UnflattenedCompiledStylesValue<'a>>,
  InjectableStylesMap,
) {
  let b = &stylex_oxc_ast::AstBuilder::new(state.allocator());
  let Some(variables) = nested_variables.as_expr().and_then(|expr| expr.as_object()) else {
    stylex_panic!("{}", VALUES_MUST_BE_OBJECT)
  };

  let nested_variables = object_lit_to_nested_vars_config(b, variables);
  let flat_variables = flatten_nested_vars_config(b, &nested_variables);
  let flat_variables = expr_map_to_evaluate_result(b, flat_variables);
  let (flat_result, injectable_styles) = stylex_define_vars(&flat_variables, state);

  // The separator-free group name stays a leaf when unflattened.
  (unflatten_object(&flat_result), injectable_styles)
}
