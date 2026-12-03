//! Tests for `BaseCSSType`, its `From` impls and the CSS-value reader.

use crate::base_css_type::{BaseCSSType, css_value_of};
use stylex_ast::ast::factories::create_object_lit;
use stylex_enums::value_with_default::ValueWithDefault;
use stylex_oxc_ast::{
  AstBuilder,
  ast::{ObjectExpression, ObjectProperty, ObjectPropertyKind, PropertyKey},
  testing::test_allocator,
};
use stylex_values as sv;

// ---------- helpers ----------

fn unwrap_props<'a>(object: ObjectExpression<'a>) -> Vec<ObjectProperty<'a>> {
  object
    .properties
    .into_iter()
    .map(|p| match p {
      ObjectPropertyKind::ObjectProperty(prop) => prop.unbox(),
      _ => panic!("expected non-spread prop"),
    })
    .collect()
}

fn key_of(kv: &ObjectProperty<'_>) -> String {
  match &kv.key {
    PropertyKey::StringLiteral(s) => s.value.as_str().unwrap_or("").to_string(),
    PropertyKey::StaticIdentifier(i) => i.name.to_string(),
    _ => panic!("unexpected key kind"),
  }
}

// ---------- value_to_props ----------

#[test]
fn value_to_props_number_custom_key() {
  let b = AstBuilder::new(test_allocator());
  let props = BaseCSSType::value_to_props(&b, ValueWithDefault::Number(7.0), Some("custom".into()));
  let kv = unwrap_props(create_object_lit(&b, props)).pop().unwrap();
  assert_eq!(key_of(&kv), "custom");
}

// ---------- From<BaseCSSType> for Expr ----------

// ---------- From<ObjectLit> for BaseCSSType ----------

// ---------- folded-value helpers ----------

fn string(value: &str) -> sv::Node {
  sv::Node::string(value)
}

fn ident(name: &str) -> sv::Node {
  sv::Node::made(sv::Value::Opaque(sv::Opaque::new(sv::OpaqueKind::Ident(
    name.into(),
  ))))
}

fn null() -> sv::Node {
  sv::Node::made(sv::Value::Null)
}

fn pair(key: &str, value: sv::Node) -> sv::Prop {
  sv::Prop::KeyValue(sv::KeyValue::new(sv::Key::Ident(key.into()), value))
}

fn object(props: Vec<sv::Prop>) -> sv::Object {
  sv::Object::new(props)
}

fn object_node(props: Vec<sv::Prop>) -> sv::Node {
  sv::Node::made(sv::Value::Object(object(props)))
}

// ---------- BaseCSSType::from_object ----------

#[test]
fn from_object_accepts_nested_value_map() {
  let outer = object(vec![
    pair("syntax", string("<color>")),
    pair(
      "value",
      object_node(vec![
        pair("default", string("red")),
        pair("states", object_node(vec![pair("hover", string("blue"))])),
      ]),
    ),
  ]);
  let css = BaseCSSType::from_object(&outer);
  if let ValueWithDefault::Map(map) = &css.value {
    assert!(map.contains_key("states"));
    if let Some(ValueWithDefault::Map(nested_map)) = map.get("states") {
      assert!(nested_map.contains_key("hover"));
    } else {
      panic!("expected nested Map");
    }
  } else {
    panic!("expected Map value");
  }
}

#[test]
fn from_object_promotes_a_plain_value_to_the_default() {
  let outer = object(vec![
    pair("syntax", string("<length>")),
    pair("value", string("1px")),
  ]);
  let css = BaseCSSType::from_object(&outer);
  assert_eq!(
    css.value,
    ValueWithDefault::Map(stylex_utils::collections::FxIndexMap::from_iter([(
      "default".to_owned(),
      ValueWithDefault::String("1px".into())
    )]))
  );
}

#[test]
#[should_panic(expected = "Value must")]
fn from_object_panics_on_non_lit_non_object_value() {
  // An identifier is neither a literal nor an object, so the catch-all refuses it.
  let outer = object(vec![
    pair("syntax", string("<color>")),
    pair("value", ident("noSuchThing")),
  ]);
  BaseCSSType::from_object(&outer);
}

#[test]
#[should_panic(expected = "Expected a string value")]
fn from_object_panics_when_promoted_lit_is_not_string() {
  // value: null (a literal but not a string) fails string conversion.
  let outer = object(vec![
    pair("syntax", string("<color>")),
    pair("value", null()),
  ]);
  BaseCSSType::from_object(&outer);
}

#[test]
#[should_panic(expected = "Expected a string value")]
fn from_object_panics_when_deeply_nested_value_is_null_lit() {
  let outer = object(vec![
    pair("syntax", string("<color>")),
    pair(
      "value",
      object_node(vec![
        pair("default", string("red")),
        pair("states", object_node(vec![pair("hover", null())])),
      ]),
    ),
  ]);
  BaseCSSType::from_object(&outer);
}

#[test]
#[should_panic(expected = "Value must be a string")]
fn from_object_panics_when_deeply_nested_value_is_non_lit_non_object() {
  let outer = object(vec![
    pair("syntax", string("<color>")),
    pair(
      "value",
      object_node(vec![
        pair("default", string("red")),
        pair("states", object_node(vec![pair("hover", ident("bad"))])),
      ]),
    ),
  ]);
  BaseCSSType::from_object(&outer);
}

#[test]
#[should_panic(expected = "Expected a string value")]
fn from_object_panics_when_mid_level_value_is_null_lit() {
  let outer = object(vec![
    pair("syntax", string("<color>")),
    pair("value", object_node(vec![pair("default", null())])),
  ]);
  BaseCSSType::from_object(&outer);
}

// The catch-alls below must name the node kind.

#[test]
#[should_panic(expected = "Value must be a string or object, but got: Identifier")]
fn from_object_panics_when_mid_level_value_is_non_lit_non_object() {
  let outer = object(vec![
    pair("syntax", string("<color>")),
    pair("value", object_node(vec![pair("default", ident("bad"))])),
  ]);
  BaseCSSType::from_object(&outer);
}

#[test]
#[should_panic(expected = "Value must be a string, but got: Identifier")]
fn from_object_panics_when_deep_level_value_is_non_lit() {
  let outer = object(vec![
    pair("syntax", string("<color>")),
    pair(
      "value",
      object_node(vec![pair(
        "default",
        object_node(vec![pair("@media x", ident("bad"))]),
      )]),
    ),
  ]);
  BaseCSSType::from_object(&outer);
}

#[test]
fn to_node_writes_syntax_then_value() {
  let css = BaseCSSType {
    syntax: "<length>".to_string().into(),
    value: ValueWithDefault::Map(stylex_utils::collections::FxIndexMap::from_iter([(
      "default".to_owned(),
      ValueWithDefault::String("1px".into()),
    )])),
  };
  let node = css.to_node();
  let object = node.value.as_object().expect("object");
  let keys: Vec<_> = object.key_values().map(|kv| kv.key.clone()).collect();
  assert_eq!(
    keys,
    [sv::Key::Str("syntax".into()), sv::Key::Str("value".into())]
  );
  // Reading it back gives the same type.
  assert_eq!(BaseCSSType::from_object(object), css);
}

mod css_value_of_tests {
  use super::*;

  /// The shorthand `name`, which JavaScript reads as the pair `name: name`.
  fn shorthand(name: &str) -> sv::Prop {
    sv::Prop::KeyValue(sv::KeyValue {
      key: sv::Key::Ident(name.into()),
      value: ident(name),
      shorthand: true,
    })
  }

  /// What `css_value_of` answers: the value's kind, or the panic message.
  fn outcome_of(value: sv::Node) -> Result<String, String> {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));

    let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
      let (node, css_type) = css_value_of(&value);
      format!("{} typed={}", node.value.node_kind(), css_type.is_some())
    }));

    std::panic::set_hook(previous);

    answer.map_err(|payload| {
      payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .unwrap_or_else(|| "a panic carrying no message".to_owned())
    })
  }

  #[test]
  fn a_shorthand_syntax_answers_what_its_pair_answers() {
    let short = outcome_of(object_node(vec![
      shorthand("syntax"),
      pair("value", sv::Node::number(10.0)),
    ]));
    let spelled = outcome_of(object_node(vec![
      pair("syntax", ident("syntax")),
      pair("value", sv::Node::number(10.0)),
    ]));

    assert_eq!(short, spelled);
  }

  #[test]
  fn a_plain_value_has_no_type() {
    assert_eq!(
      outcome_of(string("red")),
      Ok("StringLiteral typed=false".to_owned())
    );
    assert_eq!(
      outcome_of(object_node(vec![pair("default", string("red"))])),
      Ok("ObjectExpression typed=false".to_owned())
    );
  }

  #[test]
  fn a_typed_value_answers_its_value() {
    assert_eq!(
      outcome_of(object_node(vec![
        pair("syntax", string("<length>")),
        pair("value", string("1px")),
      ])),
      Ok("StringLiteral typed=true".to_owned())
    );
  }
}

mod css_value_of_panic_tests {
  use super::*;

  #[test]
  #[should_panic]
  fn syntax_obj_with_num_key_prop_hits_false_branch() {
    // A numeric key in the syntax object panics in the conversion.
    let value = object_node(vec![
      pair("syntax", string("<length>")),
      sv::Prop::KeyValue(sv::KeyValue::new(
        sv::Key::Num(42.0),
        sv::Node::number(10.0),
      )),
      pair("value", sv::Node::number(10.0)),
    ]);
    css_value_of(&value);
  }

  #[test]
  #[should_panic]
  fn panics_on_spread_inside_syntax_obj_find() {
    let value = object_node(vec![pair("syntax", string("<length>")), sv::Prop::Spread]);
    css_value_of(&value);
  }

  #[test]
  #[should_panic]
  fn panics_on_getter_beside_a_syntax_key() {
    let value = object_node(vec![pair("syntax", string("<length>")), sv::Prop::Other]);
    css_value_of(&value);
  }
}
