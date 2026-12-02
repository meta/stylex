//! Tests for the object and member key readers.

use super::{first_prop, first_property, member};
use crate::ast::{
  keys::{
    collect_object_lit_keys, named_key_value, namespace_name_from_member_prop,
    namespace_name_from_prop_key, prop_as_key_value, try_namespace_name_from_prop_key,
  },
  views::{member_prop, prop_name},
};

// ---------- namespace_name_from_prop_key ----------

// ---------- try_namespace_name_from_prop_key ----------

/// Both readers agree on every shape with a readable name.
#[test]
fn both_readers_agree_on_every_readable_shape() {
  let keys = [
    "({ root: 0 })",
    "({ 'a key': 0 })",
    "({ 1e21: 0 })",
    "({ 12n: 0 })",
    "({ ['root']: 0 })",
    "({ [7]: 0 })",
    "({ [12n]: 0 })",
    "({ [`root`]: 0 })",
    "({ [`a${value}b`]: 0 })",
    "({ [null]: 0 })",
    "({ [name]: 0 })",
  ];

  for source in keys {
    let key = prop_name(first_property(source));
    assert_eq!(
      try_namespace_name_from_prop_key(key),
      namespace_name_from_prop_key(key),
      "the two readers disagree on {source}"
    );
  }

  assert_eq!(
    namespace_name_from_prop_key(prop_name(first_property("({ 1e21: 0 })"))).as_deref(),
    Some("1e+21")
  );
}

// ---------- namespace_name_from_member_prop ----------

#[test]
fn refuses_a_private_member() {
  let program = stylex_oxc_ast::testing::parse_program(
    "class A { #secret; m() { return this.#secret; } }",
    stylex_oxc_ast::testing::es_jsx(),
  );
  let program: &'static _ = Box::leak(Box::new(program));
  let stylex_oxc_ast::ast::Statement::ClassDeclaration(class) = &program.body[0] else {
    panic!("not a class")
  };
  let stylex_oxc_ast::ast::ClassElement::MethodDefinition(method) = &class.body.body[1] else {
    panic!("not a method")
  };
  let stylex_oxc_ast::ast::Statement::ReturnStatement(ret) =
    &method.value.body.as_ref().unwrap().statements[0]
  else {
    panic!("not a return")
  };
  let member = ret
    .argument
    .as_ref()
    .unwrap()
    .as_member_expression()
    .unwrap();

  assert_eq!(namespace_name_from_member_prop(member_prop(member)), None);
}

#[test]
fn names_a_member_by_its_key() {
  assert_eq!(
    namespace_name_from_member_prop(member_prop(member("a.root"))).as_deref(),
    Some("root")
  );
  assert_eq!(
    namespace_name_from_member_prop(member_prop(member("a[('root')]"))).as_deref(),
    Some("root")
  );
  assert_eq!(
    namespace_name_from_member_prop(member_prop(member("a[b]"))),
    None
  );
}

// ---------- prop_as_key_value ----------

#[test]
fn refuses_a_getter() {
  assert!(prop_as_key_value(first_prop("({ get root() {} })")).is_none());
  assert!(prop_as_key_value(first_prop("({ root })")).is_none());
  assert!(prop_as_key_value(first_prop("({ root: 1 })")).is_some());
}

// ---------- named_key_value ----------

#[test]
#[should_panic(expected = "The spread operator (...) is not supported in this context.")]
fn refuses_a_spread_it_cannot_name() {
  named_key_value(first_prop("({ ...rest })"));
}

#[test]
#[should_panic(expected = "A style value can only contain an array, string or number.")]
fn refuses_a_property_that_carries_no_value() {
  named_key_value(first_prop("({ root() {} })"));
}

#[test]
#[should_panic(expected = "The key has no name at compile time.")]
fn refuses_a_key_with_no_name() {
  named_key_value(first_prop("({ [runtime]: 1 })"));
}

// ---------- collect_object_lit_keys ----------

#[test]
fn collects_the_literal_keys_in_order() {
  let keys: Vec<String> =
    collect_object_lit_keys(super::object("({ a: 1, 'b': 2, a: 3, c, [d]: 4, 5: 5 })"))
      .map(|key| key.to_string())
      .collect();
  assert_eq!(keys, vec!["a", "b", "a", "5"]);
}
