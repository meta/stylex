use stylex_macros::stylex_panic;
use stylex_nested_config::nested::{
  flatten_nested_overrides_config, object_to_nested_string_config, object_to_nested_vars_config,
};
use stylex_structures::nested::flatten_nested_string_config;
use stylex_values::Node;

use crate::shared::{
  style_host::StyleHost,
  transformers::stylex_create_theme::stylex_create_theme,
  utils::{
    core::stylex_nested_utils::{node_map_to_object, string_map_to_object},
    style_validators::ThemeVarsInput,
  },
};
use stylex_constants::constants::messages::{THEME_VARS_MUST_BE_OBJECT, VALUES_MUST_BE_OBJECT};
use stylex_state::types::{FlatCompiledStyles, InjectableStylesMap};

/// `host` resolves identifiers against an empty function map, as [`stylex_create_theme`] does.
pub(crate) fn stylex_create_theme_nested(
  theme_vars: ThemeVarsInput,
  nested_overrides: &Node,
  host: &mut dyn StyleHost,
  typed_variables: &mut InjectableStylesMap,
) -> (FlatCompiledStyles, InjectableStylesMap) {
  let flat_theme_vars = match theme_vars {
    ThemeVarsInput::Value(Some(node)) => {
      let Some(obj) = node.value.as_object() else {
        stylex_panic!("{}", THEME_VARS_MUST_BE_OBJECT)
      };

      let nested_theme_vars = object_to_nested_string_config(obj);
      let flat_theme_vars = flatten_nested_string_config(&nested_theme_vars);
      ThemeVarsInput::Value(Some(string_map_to_object(flat_theme_vars)))
    },
    group @ ThemeVarsInput::Group(_) => group,
    ThemeVarsInput::Value(None) => stylex_panic!("{}", THEME_VARS_MUST_BE_OBJECT),
  };

  let Some(overrides) = nested_overrides.value.as_object() else {
    stylex_panic!("{}", VALUES_MUST_BE_OBJECT)
  };

  let nested_overrides = object_to_nested_vars_config(overrides);
  let flat_overrides = flatten_nested_overrides_config(&nested_overrides);
  let flat_overrides = node_map_to_object(flat_overrides);

  stylex_create_theme(flat_theme_vars, &flat_overrides, host, typed_variables)
}
