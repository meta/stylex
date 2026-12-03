use std::rc::Rc;

use crate::shared::style_host::StyleState;
use stylex_macros::stylex_panic;
use stylex_structures::{
  base_css_type::css_value_of,
  value_read::{key_name, key_values},
};
use stylex_utils::collections::FxIndexMap as IndexMap;
use stylex_values::Node;

use crate::shared::utils::core::define_vars_utils::{DefinedVar, construct_css_variables_string};
use stylex_constants::constants::{
  common::VAR_GROUP_HASH_KEY,
  messages::{EXPORT_ID_NOT_SET, VALUES_MUST_BE_OBJECT},
};
use stylex_state::{
  flat_compiled_styles_value::FlatCompiledStylesValue,
  types::{FlatCompiledStyles, InjectableStylesMap},
};
use stylex_utils::hash::{create_authored_or_hashed_key, create_hash};

pub(crate) fn stylex_define_vars(
  variables: &Node,
  state: &mut dyn StyleState,
) -> (FlatCompiledStyles, InjectableStylesMap) {
  let export_id = match state.export_id() {
    Some(id) => id.to_owned(),
    None => stylex_panic!("{}", EXPORT_ID_NOT_SET),
  };

  let var_group_hash = format!(
    "{}{}",
    state.options().class_name_prefix,
    create_hash(export_id.as_str())
  );

  let Some(variables) = variables.value.as_object() else {
    stylex_panic!("{}", VALUES_MUST_BE_OBJECT)
  };

  let class_name_prefix = state.options().class_name_prefix.clone();

  let key_values = key_values(variables);

  let mut variables_map = IndexMap::with_capacity_and_hasher(key_values.len(), Default::default());
  let mut theme_variables_objects =
    FlatCompiledStyles::with_capacity_and_hasher(key_values.len() + 1, Default::default());

  for key_value in key_values.iter() {
    let key = key_name(&key_value.key).into_owned();

    // The namespace a variable hashes under is `fileName//themeName`.
    let name_hash = create_authored_or_hashed_key(&class_name_prefix, &export_id, &key);

    let (css_value, css_type) = css_value_of(&key_value.value);

    theme_variables_objects.insert(
      key.clone(),
      Rc::new(FlatCompiledStylesValue::String(format!(
        "var(--{})",
        name_hash
      ))),
    );

    variables_map.insert(
      key,
      DefinedVar {
        hash_name: name_hash,
        value: css_value,
        css_type,
      },
    );
  }

  // `@property` rules come first; the variable rules are appended after them.
  let mut injectable_types =
    InjectableStylesMap::with_capacity_and_hasher(key_values.len(), Default::default());

  let injectable_styles =
    construct_css_variables_string(&variables_map, &var_group_hash, &mut injectable_types);

  theme_variables_objects.insert(
    VAR_GROUP_HASH_KEY.to_owned(),
    Rc::new(FlatCompiledStylesValue::String(var_group_hash)),
  );

  injectable_types.extend(injectable_styles);

  (theme_variables_objects, injectable_types)
}
