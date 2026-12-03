// Source: crates/stylex-js/src/helpers.rs

use super::*;
use stylex_ast::ast::views::member_prop;
use stylex_oxc_ast::{ast::Expression as Expr, testing::parse_expr};

fn ident_expr(name: &str) -> &'static Expr<'static> {
  expr(name)
}

fn expr(source: &str) -> &'static Expr<'static> {
  Box::leak(Box::new(parse_expr(source)))
}

/// The property of `obj.<source>`, or of `obj<source>` when `source` starts with `[`.
fn member(source: &str) -> MemberProp<'static, 'static> {
  let text = match source.starts_with('[') {
    true => format!("obj{source}"),
    false => format!("obj.{source}"),
  };
  match expr(&text).as_member_expression() {
    Some(member) => member_prop(member),
    None => panic!("`{text}` is not a member expression"),
  }
}

fn member_ident(name: &str) -> MemberProp<'static, 'static> {
  member(name)
}

#[test]
fn valid_callee_detection() {
  assert!(is_valid_callee(ident_expr("Math")));
  assert!(!is_valid_callee(ident_expr("console")));
  assert!(!is_valid_callee(expr("1")));
}

#[test]
#[should_panic(expected = "The function being called must be a static identifier.")]
fn get_callee_name_panics_for_non_identifier() {
  let _ = get_callee_name(expr("-x"));
}

#[test]
fn method_sets_detect_expected_members() {
  let assign = member_ident("assign");
  let push = member_ident("push");
  let map = member_ident("map");

  assert!(!is_valid_callee_method("Object", &assign));
  assert!(is_mutating_object_method(&assign));

  assert!(!is_valid_callee_method("Object", &push));
  assert!(!is_mutating_object_method(&push));

  assert!(!is_valid_callee_method("Object", &map));
  assert!(!is_mutating_object_method(&map));

  assert!(is_valid_callee_method("Object", &member_ident("keys")));
  assert!(is_valid_callee_method("Math", &member_ident("max")));
  assert!(!is_valid_callee_method("Math", &member_ident("keys")));
  assert!(!is_valid_callee_method("Object", &member_ident("max")));

  assert!(!is_valid_callee_method("Reflect", &member_ident("get")));
}

#[test]
fn computed_props_are_not_classified_as_identifier_methods() {
  let computed = member("['assign']");

  assert!(!is_valid_callee_method("Object", &computed));
  assert!(!is_mutating_object_method(&computed));
  assert_eq!(is_id_prop(&computed), Some("assign"));
}

#[test]
#[should_panic(expected = "The method name in a call expression must be a static identifier.")]
fn get_method_name_panics_for_non_identifier() {
  let computed = member("[1]");
  let _ = get_method_name(&computed);
}

#[test]
#[should_panic(expected = "String value contains invalid UTF-8 encoding.")]
fn id_prop_extraction_panics_for_invalid_utf8() {
  // A lone surrogate: valid JavaScript text, invalid UTF-8 decoding.
  let computed_invalid = member("['\\uD800']");

  let _ = is_id_prop(&computed_invalid);
}

#[test]
fn a_member_write_on_a_name_is_a_mutation() {
  for source in ["a.b = 1", "a[b] = 1", "a.b++", "--a[b]", "delete a.b"] {
    assert!(is_mutation_expr(expr(source)), "{source}");
  }
  for source in ["a = 1", "a.b.c = 1", "a++", "delete a", "f().b = 1"] {
    assert!(!is_mutation_expr(expr(source)), "{source}");
  }
}
