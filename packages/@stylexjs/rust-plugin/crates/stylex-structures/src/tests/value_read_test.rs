use std::panic::{AssertUnwindSafe, catch_unwind};

use stylex_values::{
  ComputedKey, Key, KeyValue, Node, Object, Prop, Template, TemplateText, Value,
};

use super::*;

fn panic_message(f: impl FnOnce()) -> String {
  let payload = catch_unwind(AssertUnwindSafe(f)).expect_err("expected a refusal");
  payload
    .downcast_ref::<String>()
    .cloned()
    .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
    .unwrap_or_default()
}

#[test]
fn key_names_spell_numbers_as_the_language_does() {
  assert_eq!(key_name(&Key::Num(1e21)), "1e+21");
  assert_eq!(key_name(&Key::Num(-0.0)), "0");
  assert_eq!(key_name(&Key::BigInt("12".into())), "12");
  assert_eq!(key_name(&Key::Ident("color".into())), "color");
  assert_eq!(
    key_name(&Key::Computed(ComputedKey::Literal(Value::Number(0.5)))),
    "0.5"
  );
  assert_eq!(
    key_name(&Key::Computed(ComputedKey::Template(Template {
      simple: Some(TemplateText::Text("a".into()))
    }))),
    "a"
  );
}

#[test]
fn key_names_refuse_what_the_ast_reader_refused() {
  assert!(
    panic_message(|| drop(key_name(&Key::IllFormedStr(vec![0xd800].into()))))
      .contains("invalid UTF-8")
  );
  assert!(
    panic_message(
      || drop(key_name(&Key::Computed(ComputedKey::Literal(Value::Bool(
        true
      )))))
    )
    .contains("must be a string or number literal")
  );
  assert!(
    panic_message(|| drop(key_name(&Key::Computed(ComputedKey::Paren(Box::new(
      ComputedKey::Literal(Value::String("a".into()))
    ))))))
    .contains("Computed key is not a literal")
  );
  assert!(
    panic_message(
      || drop(key_name(&Key::Computed(ComputedKey::Template(Template {
        simple: None
      }))))
    )
    .contains("Computed key is not a literal")
  );
}

#[test]
fn lenient_key_names_never_refuse() {
  assert_eq!(
    key_name_lenient(&Key::IllFormedStr(vec![0xd800].into())),
    None
  );
  assert_eq!(
    key_name_lenient(&Key::Computed(ComputedKey::Paren(Box::new(
      ComputedKey::Literal(Value::String("syntax".into()))
    ))))
    .as_deref(),
    Some("syntax")
  );
  assert_eq!(
    key_name_lenient(&Key::Computed(ComputedKey::Literal(Value::Bool(true)))),
    None
  );
}

#[test]
fn literal_text_reads_strings_numbers_and_big_integers_only() {
  assert_eq!(literal_text(&Value::Number(1.5)).as_deref(), Some("1.5"));
  assert_eq!(
    literal_text(&Value::String("x".into())).as_deref(),
    Some("x")
  );
  assert_eq!(
    literal_text(&Value::BigInt("7".into())).as_deref(),
    Some("7")
  );
  assert_eq!(literal_text(&Value::Bool(true)), None);
  assert_eq!(literal_text(&Value::Null), None);
}

#[test]
fn key_values_refuse_a_spread_anywhere_before_reading() {
  let object = Object::new(vec![
    Prop::KeyValue(KeyValue::new(Key::Ident("a".into()), Node::number(1.0))),
    Prop::Spread,
  ]);
  assert!(panic_message(|| drop(key_values(&object))).contains("UNIMPLEMENTED"));
  let object = Object::new(vec![Prop::Other]);
  assert!(panic_message(|| drop(key_values(&object))).contains("A style value can only contain"));
}
