use std::rc::Rc;

use stylex_macros::stylex_panic;
use stylex_oxc_ast::{AstBuilder, ast::Expression as Expr};
use stylex_structures::base_css_type::get_css_value;

use crate::shared::utils::core::define_vars_utils::construct_css_variables_string;
use stylex_ast::ast::convertors::{convert_key_value_to_str, get_key_values_from_object};
use stylex_constants::constants::{
  common::VAR_GROUP_HASH_KEY,
  messages::{EXPORT_ID_NOT_SET, VALUES_MUST_BE_OBJECT},
};
use stylex_state::{
  evaluate_result_value::EvaluateResultValue,
  flat_compiled_styles_value::FlatCompiledStylesValue,
  state_manager::StateManager,
  types::{FlatCompiledStyles, InjectableStylesMap},
};
use stylex_utils::hash::{create_authored_or_hashed_key, create_hash};

pub(crate) fn stylex_define_vars<'a>(
  variables: &EvaluateResultValue<'a>,
  state: &mut StateManager<'a>,
) -> (FlatCompiledStyles<'a>, InjectableStylesMap) {
  let b = &AstBuilder::new(state.allocator());
  let export_id = match state.export_id.as_ref() {
    Some(id) => id.clone(),
    None => stylex_panic!("{}", EXPORT_ID_NOT_SET),
  };

  let var_group_hash = format!(
    "{}{}",
    state.options.class_name_prefix,
    create_hash(export_id.as_str())
  );

  let Some(Expr::ObjectExpression(variables)) = variables.as_expr() else {
    stylex_panic!("{}", VALUES_MUST_BE_OBJECT)
  };

  let class_name_prefix = state.options.class_name_prefix.clone();

  let key_values = get_key_values_from_object(b, variables);

  let mut variables_map = FlatCompiledStyles::with_capacity(key_values.len());
  let mut theme_variables_objects = FlatCompiledStyles::with_capacity(key_values.len() + 1);

  for key_value in key_values.iter() {
    let key = convert_key_value_to_str(key_value);

    // The namespace a variable hashes under is `fileName//themeName`.
    let name_hash = create_authored_or_hashed_key(&class_name_prefix, &export_id, &key);

    // SWC rebuilt the pair under a string key; `get_css_value` reads only its value.
    let (css_value, css_type) = get_css_value(b, key_value);
    let css_value: &'a Expr<'a> = state.allocator().alloc(css_value);

    theme_variables_objects.insert(
      key.clone(),
      Rc::new(FlatCompiledStylesValue::String(format!(
        "var(--{})",
        name_hash
      ))),
    );

    variables_map.insert(
      key,
      Rc::new(FlatCompiledStylesValue::Tuple(
        name_hash, css_value, css_type,
      )),
    );
  }

  // `@property` rules come first; the variable rules are appended after them.
  let mut injectable_types = InjectableStylesMap::with_capacity(key_values.len());

  let injectable_styles =
    construct_css_variables_string(b, &variables_map, &var_group_hash, &mut injectable_types);

  theme_variables_objects.insert(
    VAR_GROUP_HASH_KEY.to_owned(),
    Rc::new(FlatCompiledStylesValue::String(var_group_hash)),
  );

  injectable_types.extend(injectable_styles);

  (theme_variables_objects, injectable_types)
}
