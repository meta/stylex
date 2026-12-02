use crate::shared::style_host::StyleState;
use stylex_utils::collections::FxIndexMap as IndexMap;
use stylex_macros::stylex_panic;
use stylex_nested_config::nested::{flatten_nested_vars_config, object_to_nested_vars_config};

use crate::shared::{
  transformers::stylex_define_vars::stylex_define_vars,
  utils::core::stylex_nested_utils::{
    UnflattenedCompiledStylesValue, node_map_to_object, unflatten_object,
  },
};
use stylex_constants::constants::messages::VALUES_MUST_BE_OBJECT;
use stylex_state::types::InjectableStylesMap;
use stylex_values::Node;

pub(crate) fn stylex_define_vars_nested(
  nested_variables: &Node,
  state: &mut dyn StyleState,
) -> (
  IndexMap<String, UnflattenedCompiledStylesValue>,
  InjectableStylesMap,
) {
  let Some(variables) = nested_variables.value.as_object() else {
    stylex_panic!("{}", VALUES_MUST_BE_OBJECT)
  };

  let nested_variables = object_to_nested_vars_config(variables);
  let flat_variables = flatten_nested_vars_config(&nested_variables);
  let flat_variables = node_map_to_object(flat_variables);
  let (flat_result, injectable_styles) = stylex_define_vars(&flat_variables, state);

  // The separator-free group name stays a leaf when unflattened.
  (unflatten_object(&flat_result), injectable_styles)
}
