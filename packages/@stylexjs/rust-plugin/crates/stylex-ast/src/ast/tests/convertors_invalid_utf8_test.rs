//! Panic-path coverage for convertor helpers that require valid UTF-8.

use stylex_oxc_ast::ast::{Expression, StringLiteral, TemplateLiteral};

use super::expr;
use crate::ast::convertors::*;

/// A string literal holding an unpaired surrogate: valid JavaScript, no UTF-8 form.
fn lone_surrogate_str() -> &'static StringLiteral<'static> {
  match expr("'\\uD800'") {
    Expression::StringLiteral(strng) => strng,
    other => panic!("not a string: {other:?}"),
  }
}

/// A template whose only quasi cooks to an unpaired surrogate.
fn lone_surrogate_tpl() -> &'static TemplateLiteral<'static> {
  match expr("`\\uD800`") {
    Expression::TemplateLiteral(tpl) => tpl,
    other => panic!("not a template: {other:?}"),
  }
}

/// A template whose only quasi has no cooked text (an invalid escape, allowed when tagged).
fn uncooked_tpl() -> &'static TemplateLiteral<'static> {
  match expr("tag`\\unicode`") {
    Expression::TaggedTemplateExpression(tagged) => &tagged.quasi,
    other => panic!("not a tagged template: {other:?}"),
  }
}

/// `convert_tpl_to_string_lit` should panic when cooked text is missing.
#[test]
fn convert_tpl_to_string_lit_with_missing_cooked_panics() {
  let tpl = uncooked_tpl();
  let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    convert_tpl_to_string_lit(super::builder(), tpl)
  }));
  assert!(result.is_err());
}

/// `convert_tpl_to_string_lit` should panic when cooked text is invalid UTF-8.
#[test]
fn convert_tpl_to_string_lit_with_invalid_utf8_panics() {
  let tpl = lone_surrogate_tpl();
  let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    convert_tpl_to_string_lit(super::builder(), tpl)
  }));
  assert!(result.is_err());
}

/// WTF-8 conversion should panic when UTF-8 decoding fails.
#[test]
fn convert_wtf8_to_atom_invalid_utf8_panics() {
  let atom = lone_surrogate_str().value;
  let result =
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| convert_wtf8_to_atom(&atom)));
  assert!(result.is_err());
}

/// Atom extraction should panic on invalid UTF-8 payloads.
#[test]
fn convert_str_lit_to_atom_invalid_utf8_panics() {
  let str_lit = lone_surrogate_str();
  let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    convert_str_lit_to_atom(str_lit)
  }));
  assert!(result.is_err());
}

/// Cooked template extraction should panic when bytes are invalid UTF-8.
#[test]
fn extract_tpl_cooked_value_invalid_utf8_panics() {
  let elem = &lone_surrogate_tpl().quasis[0];
  let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    extract_tpl_cooked_value(elem)
  }));
  assert!(result.is_err());
}

/// Cooked template extraction should panic when no cooked value exists.
#[test]
fn extract_tpl_cooked_value_missing_cooked_panics() {
  let elem = &uncooked_tpl().quasis[0];
  let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    extract_tpl_cooked_value(elem)
  }));
  assert!(result.is_err());
}

/// Borrowed string extraction should panic on invalid UTF-8 payloads.
#[test]
fn convert_atom_to_str_ref_invalid_utf8_panics() {
  let atom = lone_surrogate_str().value;
  let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    convert_atom_to_str_ref(&atom)
  }));
  assert!(result.is_err());
}
