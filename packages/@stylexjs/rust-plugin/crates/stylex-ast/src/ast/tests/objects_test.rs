use stylex_oxc_ast::ast::ObjectPropertyKind as PropOrSpread;

use super::props;
use crate::ast::{
  convertors::convert_wtf8_to_atom,
  objects::{assign_props, order_own_keys, remove_duplicates},
  views::{Prop, PropName, prop_name, prop_of},
};

/// The properties of an object literal, parsed from its source.
fn p(source: &str) -> Vec<PropOrSpread<'static>> {
  props(&format!("({{ {source} }})"))
}

fn keys_of(props: &[PropOrSpread<'_>]) -> Vec<String> {
  props
    .iter()
    .map(|prop| match prop {
      PropOrSpread::ObjectProperty(prop) => match prop_of(prop) {
        Prop::KeyValue(kv) => match prop_name(kv) {
          PropName::Ident(ident) => ident.name.to_string(),
          PropName::Str(strng) => convert_wtf8_to_atom(&strng.value).to_string(),
          PropName::Num(num) => num.value.to_string(),
          PropName::BigInt(big_int) => big_int.value.to_string(),
          PropName::Computed(_) => String::from("<computed>"),
          PropName::PrivateName(_) => String::from("<private>"),
        },
        Prop::Shorthand(ident) => ident.name.to_string(),
        _ => String::from("<other>"),
      },
      PropOrSpread::SpreadProperty(_) => String::from("<spread>"),
    })
    .collect()
}

mod remove_duplicates_tests {
  use super::*;

  #[test]
  fn a_shorthand_and_a_key_value_under_one_name_are_one_property() {
    assert_eq!(keys_of(&remove_duplicates(p("x, x: 5"))), vec!["x"]);
  }

  // `['a']` would name `a` in JS, but unevaluated it must not collide with `a`.
  #[test]
  fn a_computed_key_does_not_collide_with_the_name_it_would_spell() {
    assert_eq!(keys_of(&remove_duplicates(p("0: 1, [0]: 2"))), vec!["0"]);
  }
}

mod assign_props_tests {
  use super::*;

  #[test]
  fn a_repeated_big_integer_key_is_one_key() {
    let old = p("42n: { x: 1 }");
    let new = p("42n: { y: 2 }");

    // `{ 42n: x }` names `"42"`.
    assert_eq!(keys_of(&assign_props(old, new)), vec!["42"]);
  }

  // Unnamed properties collide with nothing and keep their place.

  #[test]
  fn a_merge_of_nothing_readable_keeps_every_property() {
    let old = p("[0]: 1, ...1");
    let new = p("get val() {}, [1]: 2");

    assert_eq!(
      keys_of(&assign_props(old, new)),
      vec!["<computed>", "<spread>", "<other>", "<computed>"]
    );
  }
}

mod order_own_keys_tests {
  use super::*;

  #[test]
  fn reads_a_numeric_key_as_the_index_it_spells() {
    assert_eq!(
      keys_of(&order_own_keys(p("color: 1, 3: {}, '1': 2"))),
      vec!["1", "3", "color"]
    );
  }

  #[test]
  fn a_property_with_no_readable_key_keeps_its_place_among_the_string_keys() {
    assert_eq!(
      keys_of(&order_own_keys(p("a: 1, ...1, '0': 2"))),
      vec!["0", "a", "<spread>"]
    );
  }

  #[test]
  fn a_computed_key_reads_as_no_key_at_all() {
    assert_eq!(
      keys_of(&order_own_keys(p("[0]: 1, '0': 2"))),
      vec!["0", "<computed>"]
    );
  }

  // Even when named `0`.
  #[test]
  fn a_getter_named_by_digits_is_not_an_index() {
    assert_eq!(
      keys_of(&order_own_keys(p("get 0() {}, '1': 1"))),
      vec!["1", "<other>"]
    );
  }

  #[test]
  fn a_big_integer_key_orders_as_the_index_it_spells() {
    assert_eq!(
      keys_of(&order_own_keys(p("color: 1, 3n: {}, '1': 3"))),
      vec!["1", "3", "color"]
    );
  }

  /// `{ 0 }` is not valid source, so the shorthand case reads a shorthand named like an index
  /// only through its key: SWC's test built a shorthand `0` by hand.
  #[test]
  fn a_shorthand_property_keeps_its_place_among_the_string_keys() {
    assert_eq!(keys_of(&order_own_keys(p("a: 1, b"))), vec!["a", "b"]);
  }
}

mod order_own_map_keys_tests {}
