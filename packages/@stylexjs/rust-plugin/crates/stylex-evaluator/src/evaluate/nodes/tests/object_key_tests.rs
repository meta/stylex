//! Tests object-key coercion, refusals and duplicate-key handling.

use crate::evaluate::evaluate_obj_key;
use crate::evaluate::source_evaluation::*;
use stylex_ast::ast::convertors::convert_atom_to_string;
use stylex_constants::constants::messages::KEY_HAS_NO_NAME;
use stylex_oxc_ast::ast::{Expression as Expr, ObjectPropertyKind};
use stylex_state::{
  evaluate_result_value::EvaluateResultValue, functions::FunctionMap, state_manager::StateManager,
};
use stylex_structures::stylex_options::StyleXOptions;

/// A lone high surrogate, which Rust `str` cannot represent. oxc's parser keeps the code unit.
const LONE_SURROGATE: &str = r"'\uD83D'";

/// Evaluates the key of the one property of `({ <key>: 1 })`.
fn key_of(key: &str) -> Result<String, Option<String>> {
  let allocator = test_allocator();
  let object = crate::tests::scaffolding::parse_expr_in(allocator, &format!("({{ {key}: 1 }})"));
  let Expr::ParenthesizedExpression(paren) = &object else {
    panic!("expected a parenthesized object, got {object:?}");
  };
  let Expr::ObjectExpression(object) = &paren.expression else {
    panic!("expected an object, got {:?}", paren.expression);
  };
  let Some(ObjectPropertyKind::ObjectProperty(property)) = object.properties.first() else {
    panic!("expected one key-value property in `{key}`");
  };

  let mut state = StateManager::new(allocator, StyleXOptions::default());
  let result = evaluate_obj_key(property, &mut state, &FunctionMap::default());

  match (result.confident, result.value) {
    (true, Some(EvaluateResultValue::Expr(Expr::StringLiteral(text)))) => {
      Ok(convert_atom_to_string(&text.value))
    },
    (true, other) => panic!("expected a string key, got {:?}", other),
    (false, _) => Err(result.reason),
  }
}

fn big_int_key(digits: u64) -> String {
  format!("{digits}n")
}

fn computed(expr: &str) -> String {
  format!("[{expr}]")
}

#[test]
fn a_big_integer_key_names_its_digits() {
  assert_eq!(key_of(&big_int_key(1)), Ok(String::from("1")));
  assert_eq!(key_of(&big_int_key(0)), Ok(String::from("0")));
  assert_eq!(
    key_of(&big_int_key(u64::MAX)),
    Ok(String::from("18446744073709551615")),
    "a value past what a number holds is still written out in full"
  );
}

#[test]
fn a_computed_key_with_no_string_at_all_refuses_as_a_key() {
  assert_eq!(
    key_of(&computed("(() => 1)")),
    Err(Some(KEY_HAS_NO_NAME.to_string()))
  );

  assert_eq!(
    key_of(&computed(LONE_SURROGATE)),
    Err(Some(KEY_HAS_NO_NAME.to_string()))
  );

  assert_eq!(
    key_of(LONE_SURROGATE),
    Err(Some(KEY_HAS_NO_NAME.to_string()))
  );
}
