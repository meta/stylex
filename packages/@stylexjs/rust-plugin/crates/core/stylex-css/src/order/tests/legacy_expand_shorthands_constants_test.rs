use crate::order::constants::legacy_expand_shorthands_order::{Shorthands, expansion};
use crate::structures::order_pair::OrderPair;

#[test]
fn aliases_get_float_none() {
  let result = expansion("float").unwrap().apply(None).unwrap();
  assert_eq!(result[0], OrderPair("float".into(), None));
}

#[test]
fn aliases_get_clear_none() {
  let result = expansion("clear").unwrap().apply(None).unwrap();
  assert_eq!(result[0], OrderPair("clear".into(), None));
}

/// Upstream's rejection text, restated rather than shared so the wording is actually tested.
fn rejection(json_of_raw_value: &str) -> String {
  format!("invalid \"listStyle\" value of {}", json_of_raw_value)
}

/// The rejection for `raw_value`, or a failure naming what it expanded to.
fn list_style_err(raw_value: &str) -> String {
  let func = match Shorthands::get("listStyle") {
    Some(func) => func,
    None => panic!("expected \"listStyle\" to be a known shorthand"),
  };

  match func.apply(Some(raw_value.into())) {
    Ok(pairs) => panic!(
      "expected listStyle {:?} to be rejected, got {:?}",
      raw_value, pairs
    ),
    Err(err) => err,
  }
}

#[test]
fn shorthands_list_style_duplicate_position() {
  assert_eq!(
    list_style_err("inside outside"),
    rejection("\"inside outside\"")
  );
}

#[test]
fn shorthands_list_style_duplicate_type() {
  assert_eq!(list_style_err("disc square"), rejection("\"disc square\""));
}

// No parity reference, since Babel throws on these values.

#[test]
fn list_style_refuses_an_image_beside_an_empty_part() {
  assert_eq!(
    list_style_err("url(a.png) /**/"),
    rejection("\"url(a.png) /**/\"")
  );
}
