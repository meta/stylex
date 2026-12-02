use indexmap::IndexMap;
use stylex_ast::ast::convertors::{
  convert_key_value_to_str, convert_lit_to_string, get_key_values_from_object, key_value_name,
};
use stylex_ast::ast::factories::{
  create_key_value_prop, create_object_expression, create_object_lit, create_string_key_value_prop,
};
use stylex_ast::ast::keys::try_namespace_name_from_prop_key;
use stylex_ast::ast::views::{Prop, prop_name, prop_of};
use stylex_constants::constants::messages::{SPREAD_NOT_SUPPORTED, VALUE_MUST_BE_STRING};
use stylex_enums::{css_syntax::CSSSyntax, value_with_default::ValueWithDefault};
use stylex_macros::{stylex_panic, stylex_unimplemented};
use stylex_oxc_ast::{
  AstBuilder,
  allocator::GetAllocator,
  ast::{Expression as Expr, ObjectExpression as ObjectLit, ObjectProperty, ObjectPropertyKind},
  clone_keep,
};
use stylex_utils::node_kind::get_expr_node_kind;

impl BaseCSSType {
  /// SWC's `Expr::from(BaseCSSType)`: the `{ syntax, value }` object, built in `b`'s arena.
  pub fn to_expr<'a>(self, b: &AstBuilder<'a>) -> Expr<'a> {
    let syntax_prop =
      create_string_key_value_prop(b, "syntax", format!("{}", self.syntax).as_str());

    let mut props = vec![syntax_prop];

    props.extend(BaseCSSType::value_to_props(b, self.value, None));

    create_object_expression(b, props)
  }
}

#[derive(Debug, PartialEq, Clone, Hash)]
pub struct BaseCSSType {
  pub value: ValueWithDefault,
  pub syntax: CSSSyntax,
}

impl BaseCSSType {
  pub fn value_to_props<'a>(
    b: &AstBuilder<'a>,
    value: ValueWithDefault,
    top_key: Option<String>,
  ) -> Vec<ObjectPropertyKind<'a>> {
    match value {
      ValueWithDefault::Number(n) => {
        let value_prop = create_string_key_value_prop(
          b,
          top_key.unwrap_or(String::from("value")).as_str(),
          n.to_string().as_str(),
        );
        vec![value_prop]
      },
      ValueWithDefault::String(s) => {
        let value_prop = create_string_key_value_prop(
          b,
          top_key.unwrap_or(String::from("value")).as_str(),
          s.as_str(),
        );
        vec![value_prop]
      },
      ValueWithDefault::Map(map) => {
        let mut local_props = Vec::with_capacity(map.len());

        for (key, val) in map {
          let props_to_extend = BaseCSSType::value_to_props(b, val, Some(key));
          local_props.extend(props_to_extend);
        }

        let object_expr = create_object_expression(b, local_props);
        let prop = create_key_value_prop(
          b,
          top_key.unwrap_or("value".to_string()).as_str(),
          object_expr,
        );

        vec![prop]
      },
    }
  }
}

/// Splits a `defineVars` `{ syntax, value }` object into its value and `@property` type;
/// a plain value comes back with no type. The value is an arena clone (contexts kept).
pub fn get_css_value<'a>(
  b: &AstBuilder<'a>,
  key_value: &ObjectProperty<'a>,
) -> (Expr<'a>, Option<BaseCSSType>) {
  let allocator = b.allocator();
  let Expr::ObjectExpression(obj) = &key_value.value else {
    return (clone_keep(&key_value.value, allocator), None);
  };

  // Without both `syntax` and `value` the object is an ordinary value.
  let Some(value) = value_named(obj, "syntax").and_then(|_| value_named(obj, "value")) else {
    return (clone_keep(&key_value.value, allocator), None);
  };

  (
    clone_keep(value, allocator),
    Some(BaseCSSType::from_object(b, obj)),
  )
}

/// The value under `name` in `object`, for every key spelling (bare, quoted, computed,
/// shorthand). A shorthand yields an identifier, which [`BaseCSSType`] still refuses.
fn value_named<'object, 'a>(
  object: &'object ObjectLit<'a>,
  name: &str,
) -> Option<&'object Expr<'a>> {
  object.properties.iter().find_map(|prop| match prop {
    ObjectPropertyKind::SpreadProperty(_) => stylex_unimplemented!("{}", SPREAD_NOT_SUPPORTED),
    ObjectPropertyKind::ObjectProperty(prop) => match prop_of(prop) {
      // A shorthand's value is the identifier itself.
      Prop::Shorthand(ident) => (ident.name == name).then_some(&prop.value),
      // Bare, quoted and computed keys name the same property; non-static keys never match.
      Prop::KeyValue(key_value) => try_namespace_name_from_prop_key(prop_name(key_value))
        .is_some_and(|key| key == *name)
        .then_some(&key_value.value),
      _ => stylex_unimplemented!("Unsupported prop type in CSS value"),
    },
  })
}

#[cfg(test)]
#[path = "tests/base_css_type_test.rs"]
mod tests;

impl BaseCSSType {
  /// SWC's `BaseCSSType::from(ObjectLit)`.
  pub fn from_object<'a>(b: &AstBuilder<'a>, obj: &ObjectLit<'a>) -> BaseCSSType {
    let key_values = get_key_values_from_object(b, obj);
    let mut syntax: Option<CSSSyntax> = None;

    let mut values: IndexMap<String, ValueWithDefault> = IndexMap::new();

    for key_value in key_values {
      let key = key_value_name(key_value);

      match key.as_ref() {
        "syntax" => syntax = convert_lit_to_string(&key_value.value).map(|str_val| str_val.into()),
        "value" => {
          let obj_value: &ObjectLit<'a> = match &key_value.value {
            Expr::ObjectExpression(obj) => obj,
            lit if lit.is_literal() => {
              let value = match convert_lit_to_string(lit) {
                Some(v) => v,
                None => stylex_panic!("{}", VALUE_MUST_BE_STRING),
              };

              let prop = create_string_key_value_prop(b, "default", value.as_str());

              b.allocator().alloc(create_object_lit(b, vec![prop]))
            },
            _ => stylex_panic!(
              "Value must be an object or string, but got: {}",
              get_expr_node_kind(&key_value.value)
            ),
          };

          for key_value in get_key_values_from_object(b, obj_value) {
            let key = convert_key_value_to_str(key_value);

            match &key_value.value {
              Expr::ObjectExpression(obj) => {
                let mut obj_map = IndexMap::new();

                let key_values = get_key_values_from_object(b, obj);

                for key_value in key_values {
                  let key = convert_key_value_to_str(key_value);

                  match &key_value.value {
                    lit if lit.is_literal() => {
                      let value = match convert_lit_to_string(lit) {
                        Some(v) => v,
                        None => stylex_panic!("{}", VALUE_MUST_BE_STRING),
                      };

                      obj_map.insert(key, ValueWithDefault::String(value));
                    },
                    _ => stylex_panic!(
                      "Value must be a string, but got: {}",
                      get_expr_node_kind(&key_value.value)
                    ),
                  }
                }

                let value = ValueWithDefault::Map(obj_map);

                values.insert(key, value);
              },
              lit if lit.is_literal() => {
                let value = match convert_lit_to_string(lit) {
                  Some(v) => v,
                  None => stylex_panic!("{}", VALUE_MUST_BE_STRING),
                };

                values.insert(key, ValueWithDefault::String(value));
              },
              _ => stylex_panic!(
                "Value must be a string or object, but got: {}",
                get_expr_node_kind(&key_value.value)
              ),
            }
          }
        },
        _ => {
          stylex_panic!(r#"Key "{}" not support by BaseCSSType"#, key)
        },
      }
    }

    assert!(!values.is_empty(), "Invalid value in defineVars");

    assert!(
      values.contains_key("default"),
      "CSS type requires a default value but none was provided."
    );

    BaseCSSType {
      value: ValueWithDefault::Map(values),
      syntax: match syntax {
        Some(s) => s,
        None => stylex_panic!("CSS syntax definition is required for this type."),
      },
    }
  }
}
