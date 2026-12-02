use std::rc::Rc;

use crate::flat_compiled_styles_value::FlatCompiledStylesValue;
use stylex_utils::collections::FxIndexMap as IndexMap;
use stylex_macros::{stylex_panic, stylex_unimplemented};
use stylex_structures::value_read::{key_name, string_text, template_text};
use stylex_values::{Node, Object, OpaqueKind, Prop, Value};

const PROTOTYPE_KEY: &str = "__proto__";

/// Reads the names one folded object writes into `compiled_styles`, and answers the object it was told to inherit from.
pub fn read_declarations<'a>(
  compiled_styles: &mut IndexMap<String, Rc<FlatCompiledStylesValue>>,
  object: &'a Object,
) -> Option<&'a Object> {
  let mut prototype = None;

  for prop in object.props.iter() {
    let Prop::KeyValue(key_value) = prop else {
      stylex_unimplemented!("Encountered a declaration the compiler cannot read.");
    };
    if key_value.shorthand {
      stylex_unimplemented!("Encountered a declaration the compiler cannot read.");
    }

    let key = key_name(&key_value.key).into_owned();

    if key == PROTOTYPE_KEY {
      prototype = key_value.value.value.as_object();
      continue;
    }

    compiled_styles.insert(key, Rc::new(folded_value(&key_value.value)));
  }

  prototype
}

/// What one folded value holds.
/// Every one of them is written back where the call was, so a kind dropped here is a declaration the runtime never applies or a constant a reader never sees.
pub fn folded_value(node: &Node) -> FlatCompiledStylesValue {
  match &node.value {
    literal if literal.is_literal() => literal_value(literal),

    Value::Undefined => FlatCompiledStylesValue::Undefined,
    Value::Opaque(opaque) => match &opaque.kind {
      OpaqueKind::Ident(name) if name == "undefined" => FlatCompiledStylesValue::Undefined,
      OpaqueKind::Template(template) => match template_text(template) {
        Some(text) => FlatCompiledStylesValue::String(text),
        None => stylex_unimplemented!("Encountered a style value the compiler cannot read."),
      },
      _ => stylex_unimplemented!("Encountered a style value the compiler cannot read."),
    },

    Value::Object(object) => {
      let mut nested: IndexMap<String, Rc<FlatCompiledStylesValue>> =
        IndexMap::with_capacity_and_hasher(object.props.len(), Default::default());

      read_declarations(&mut nested, object);

      FlatCompiledStylesValue::Object(nested)
    },
    Value::Array(items) => FlatCompiledStylesValue::List(
      items
        .iter()
        .map(|element| match element {
          Some(element) if !element.spread => Rc::new(folded_value(&element.node)),

          _ => stylex_unimplemented!("Encountered a list element with no value of its own."),
        })
        .collect(),
    ),
    _ => {
      stylex_unimplemented!("Encountered a style value the compiler cannot read.");
    },
  }
}

fn literal_value(value: &Value) -> FlatCompiledStylesValue {
  match value {
    Value::String(_) | Value::IllFormedString(_) => {
      FlatCompiledStylesValue::String(string_text(value).unwrap_or_default().to_owned())
    },
    Value::Number(number) => FlatCompiledStylesValue::Number(*number),
    Value::Bool(value) => FlatCompiledStylesValue::Bool(*value),
    Value::Null => FlatCompiledStylesValue::Null,
    _ => {
      stylex_panic!("Encountered a literal a style value cannot hold.");
    },
  }
}
