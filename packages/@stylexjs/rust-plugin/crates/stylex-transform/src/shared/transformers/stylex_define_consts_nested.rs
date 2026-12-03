use crate::shared::style_host::StyleState;
use stylex_macros::stylex_panic;
use stylex_nested_config::nested::{flatten_nested_consts_config, object_to_nested_consts_config};
use stylex_utils::collections::FxIndexMap as IndexMap;

use crate::shared::{
  transformers::stylex_define_consts::stylex_define_consts,
  utils::core::stylex_nested_utils::{
    UnflattenedCompiledStylesValue, node_map_to_object, unflatten_object,
  },
};
use stylex_constants::constants::messages::VALUES_MUST_BE_OBJECT;
use stylex_state::types::InjectableStylesMap;
use stylex_values::Node;

pub(crate) fn stylex_define_consts_nested(
  nested_constants: &Node,
  state: &mut dyn StyleState,
) -> (
  IndexMap<String, UnflattenedCompiledStylesValue>,
  InjectableStylesMap,
) {
  let Some(constants) = nested_constants.value.as_object() else {
    stylex_panic!("{}", VALUES_MUST_BE_OBJECT)
  };

  let nested_constants = object_to_nested_consts_config(constants);
  let flat_constants = flatten_nested_consts_config(&nested_constants);
  let flat_constants = node_map_to_object(flat_constants);
  let (flat_result, injectable_styles) = stylex_define_consts(&flat_constants, state);
  let nested_result = unflatten_object(&flat_result);

  (nested_result, injectable_styles)
}
