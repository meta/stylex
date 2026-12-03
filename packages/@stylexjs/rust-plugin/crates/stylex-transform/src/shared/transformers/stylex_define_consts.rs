use std::rc::Rc;

use crate::shared::style_host::StyleState;
use stylex_macros::stylex_panic;
use stylex_structures::value_read::{key_name, key_values};
use stylex_values::Node;

use stylex_constants::constants::messages::{EXPORT_ID_NOT_SET, VALUES_MUST_BE_OBJECT};
use stylex_state::{
  folded_value::folded_value,
  types::{FlatCompiledStyles, InjectableStylesMap},
};
use stylex_types::{
  enums::data_structures::injectable_style::InjectableStyleKind,
  structures::injectable_style::InjectableConstStyle,
};
use stylex_utils::hash::create_authored_or_hashed_key;

pub(crate) fn stylex_define_consts(
  constants: &Node,
  state: &mut dyn StyleState,
) -> (FlatCompiledStyles, InjectableStylesMap) {
  let Some(constants) = constants.value.as_object() else {
    stylex_panic!("{}", VALUES_MUST_BE_OBJECT)
  };

  let class_name_prefix = state.options().class_name_prefix.clone();
  let export_id = match state.export_id().map(str::to_owned) {
    Some(id) => id,
    None => stylex_panic!("{}", EXPORT_ID_NOT_SET),
  };

  let key_values = key_values(constants);

  let mut js_output =
    FlatCompiledStyles::with_capacity_and_hasher(key_values.len(), Default::default());
  let mut injectable_types =
    InjectableStylesMap::with_capacity_and_hasher(key_values.len(), Default::default());

  for key_value in key_values.iter() {
    let key = key_name(&key_value.key).into_owned();
    // Keep the authored value kind rather than stringifying it.
    let value = Rc::new(folded_value(&key_value.value));

    let const_key = create_authored_or_hashed_key(&class_name_prefix, &export_id, &key);

    injectable_types.insert(
      const_key.clone().into(),
      Rc::new(InjectableStyleKind::Const(InjectableConstStyle {
        ltr: String::default(),
        rtl: None,
        priority: Some(0.0),
        const_key,
        const_value: value.to_json_text(),
      })),
    );

    js_output.insert(key, value);
  }

  (js_output, injectable_types)
}
