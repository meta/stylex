use stylex_ast::ast::factories::{
  create_key_value_prop, create_object_expression, create_string_key_value_prop,
};
use stylex_constants::constants::messages::{SPREAD_NOT_SUPPORTED, VALUE_MUST_BE_STRING};
use stylex_enums::{css_syntax::CSSSyntax, value_with_default::ValueWithDefault};
use stylex_macros::{stylex_panic, stylex_unimplemented};
use stylex_oxc_ast::{
  AstBuilder,
  ast::{Expression as Expr, ObjectPropertyKind as PropOrSpread},
};
use stylex_utils::collections::FxIndexMap as IndexMap;
use stylex_values::{Node, Object, Prop, Value};

use crate::value_read::{key_name, key_name_lenient, key_values, literal_text};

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
  ) -> Vec<PropOrSpread<'a>> {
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
/// a plain value comes back with no type.
pub fn css_value_of(value: &Node) -> (&Node, Option<BaseCSSType>) {
  let Some(obj) = value.value.as_object() else {
    return (value, None);
  };

  // Without both `syntax` and `value` the object is an ordinary value.
  let Some(inner) = value_named(obj, "syntax").and_then(|_| value_named(obj, "value")) else {
    return (value, None);
  };

  (inner, Some(BaseCSSType::from_object(obj)))
}

/// The value under `name` in `object`, for every key spelling (bare, quoted, computed,
/// shorthand). A shorthand yields an identifier, which [`BaseCSSType`] still refuses.
fn value_named<'object>(object: &'object Object, name: &str) -> Option<&'object Node> {
  object.props.iter().find_map(|prop| match prop {
    Prop::Spread => stylex_unimplemented!("{}", SPREAD_NOT_SUPPORTED),
    // Bare, quoted and computed keys name the same property; non-static keys never match.
    Prop::KeyValue(key_value) => key_name_lenient(&key_value.key)
      .is_some_and(|key| key == name)
      .then_some(&key_value.value),
    Prop::Other => stylex_unimplemented!("Unsupported prop type in CSS value"),
  })
}

/// The text of a literal, or the refusal for a literal with none.
fn literal_string(value: &Value) -> String {
  match literal_text(value) {
    Some(v) => v,
    None => stylex_panic!("{}", VALUE_MUST_BE_STRING),
  }
}

impl BaseCSSType {
  /// The CSS type a `{ syntax, value }` object declares.
  pub fn from_object(obj: &Object) -> BaseCSSType {
    let entries = key_values(obj);
    let mut syntax: Option<CSSSyntax> = None;

    let mut values: IndexMap<String, ValueWithDefault> = IndexMap::default();

    for key_value in entries {
      let key = key_name(&key_value.key);
      let value = &key_value.value.value;

      match key.as_ref() {
        "syntax" => {
          syntax = value
            .is_literal()
            .then(|| literal_text(value))
            .flatten()
            .map(|str_val| str_val.into())
        },
        "value" => match value {
          Value::Object(obj_value) => {
            for key_value in key_values(obj_value) {
              let key = key_name(&key_value.key).into_owned();

              match &key_value.value.value {
                Value::Object(obj) => {
                  let mut obj_map = IndexMap::default();

                  for key_value in key_values(obj) {
                    let key = key_name(&key_value.key).into_owned();

                    match &key_value.value.value {
                      literal if literal.is_literal() => {
                        obj_map.insert(key, ValueWithDefault::String(literal_string(literal)));
                      },
                      other => {
                        stylex_panic!("Value must be a string, but got: {}", other.node_kind())
                      },
                    }
                  }

                  values.insert(key, ValueWithDefault::Map(obj_map));
                },
                literal if literal.is_literal() => {
                  values.insert(key, ValueWithDefault::String(literal_string(literal)));
                },
                other => stylex_panic!(
                  "Value must be a string or object, but got: {}",
                  other.node_kind()
                ),
              }
            }
          },
          // A plain value is the default.
          literal if literal.is_literal() => {
            values.insert(
              "default".to_owned(),
              ValueWithDefault::String(literal_string(literal)),
            );
          },
          other => stylex_panic!(
            "Value must be an object or string, but got: {}",
            other.node_kind()
          ),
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

  /// The `{ syntax, value }` object this type is written back as.
  pub fn to_node(&self) -> Node {
    let mut props = vec![(
      "syntax".to_owned(),
      Node::string(format!("{}", self.syntax)),
    )];

    props.extend(Self::value_to_pairs(self.value.clone(), None));

    Node::made(Value::Object(Object::from_pairs(props)))
  }

  fn value_to_pairs(value: ValueWithDefault, top_key: Option<String>) -> Vec<(String, Node)> {
    let key = top_key.unwrap_or(String::from("value"));
    match value {
      ValueWithDefault::Number(n) => vec![(key, Node::string(n.to_string()))],
      ValueWithDefault::String(s) => vec![(key, Node::string(s))],
      ValueWithDefault::Map(map) => {
        let mut local_pairs = Vec::with_capacity(map.len());

        for (key, val) in map {
          local_pairs.extend(BaseCSSType::value_to_pairs(val, Some(key)));
        }

        vec![(
          key,
          Node::made(Value::Object(Object::from_pairs(local_pairs))),
        )]
      },
    }
  }
}

#[cfg(test)]
#[path = "tests/base_css_type_test.rs"]
mod tests;
