//! Tests for `key_value_name`, `convert_key_value_to_str` and
//! `get_key_values_from_object`.

use std::borrow::Cow;

use super::{builder, first_property, object};
use crate::ast::convertors::{
  convert_key_value_to_str, get_key_values_from_object, key_value_name,
};

// ---------- convert_key_value_to_str ----------

#[test]
fn key_computed_simple_template_literal() {
  let kv = first_property("({ [`tpl-key`]: 'ignored' })");
  assert_eq!(convert_key_value_to_str(kv), "tpl-key");
}

#[test]
#[should_panic(expected = "Computed property key must be a string or number literal")]
fn key_computed_non_string_literal_panics() {
  let kv = first_property("({ [null]: 'ignored' })");
  let _ = convert_key_value_to_str(kv);
}

#[test]
#[should_panic(expected = "Computed key is not a literal")]
fn key_computed_complex_template_panics() {
  let kv = first_property("({ [`a${x}b`]: 'ignored' })");
  let _ = convert_key_value_to_str(kv);
}

// ---------- get_key_values_from_object ----------

#[test]
#[should_panic(expected = "spread operator")]
fn spread_prop_panics() {
  let _ = get_key_values_from_object(builder(), object("({ ...rest })"));
}

#[test]
#[should_panic(expected = "style value")]
fn non_key_value_prop_panics() {
  // A getter is neither key-value nor shorthand.
  let _ = get_key_values_from_object(builder(), object("({ get g() {} })"));
}

#[test]
fn a_shorthand_comes_back_as_its_pair() {
  let pairs = get_key_values_from_object(builder(), object("({ a, b: 1 })"));
  assert_eq!(pairs.len(), 2);
  assert!(!pairs[0].shorthand);
  assert_eq!(convert_key_value_to_str(pairs[0]), "a");
}

// ---------- key_value_name ----------

/// Names the key doesn't hold are owned.
#[test]
fn a_key_that_spells_its_name_is_owned() {
  for source in [
    "({ 42: 'ignored' })",
    "({ 100n: 'ignored' })",
    "({ ['computed']: 'ignored' })",
  ] {
    assert!(matches!(
      key_value_name(first_property(source)),
      Cow::Owned(_)
    ));
  }

  assert!(matches!(
    key_value_name(first_property("({ a: 1 })")),
    Cow::Borrowed("a")
  ));
  assert!(matches!(
    key_value_name(first_property("({ 'b c': 1 })")),
    Cow::Borrowed("b c")
  ));
}
