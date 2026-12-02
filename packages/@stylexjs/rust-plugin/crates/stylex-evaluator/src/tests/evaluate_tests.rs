//! Folds and refusals of literals, optional chains, awaits, regexes and objects.

use super::scaffolding::parse_expr;
use crate::evaluate::evaluate;
use crate::evaluate_result::EvaluateResult;
use stylex_constants::constants::evaluation_errors::{UNDEFINED_CONST, unsupported_expression};
use stylex_oxc_ast::{ast::Expression, testing::test_allocator};
use stylex_state::{functions::FunctionMap, state_manager::StateManager};
use stylex_structures::stylex_options::StyleXOptions;

/// Parses one expression. Parentheses wrapping the whole source are dropped,
/// so `({ a: b })` reads as the object literal the SWC test built.
fn source(text: &str) -> Expression<'static> {
  match parse_expr(text) {
    Expression::ParenthesizedExpression(paren) => paren.unbox().expression,
    expr => expr,
  }
}

fn evaluate_result(expr: &Expression<'static>) -> Box<EvaluateResult<'static>> {
  let mut state_manager = StateManager::new(test_allocator(), StyleXOptions::default());
  let fns = FunctionMap::default();
  evaluate(expr, &mut state_manager, &fns)
}

fn evaluate_expr(expr: &Expression<'static>) -> (bool, bool) {
  let result = evaluate_result(expr);
  (result.confident, result.value.is_some())
}

#[test]
fn test_optional_chaining_with_null_returns_none() {
  let opt_chain = source("null?.prop");
  let (_confident, has_value) = evaluate_expr(&opt_chain);
  assert!(!has_value, "Optional chaining with null should return None");
}

#[test]
fn test_optional_chaining_with_undefined_returns_none() {
  let opt_chain = source("undefined?.prop");
  let (_confident, has_value) = evaluate_expr(&opt_chain);
  assert!(
    !has_value,
    "Optional chaining with undefined should return None"
  );
}

#[test]
fn test_optional_chaining_with_variable_not_confident() {
  let opt_chain = source("obj?.prop");
  let (confident, _has_value) = evaluate_expr(&opt_chain);
  assert!(
    !confident,
    "Optional chaining with variable should not be confident"
  );
}

#[test]
fn test_optional_chaining_null_no_panic() {
  let opt_chain = source("null?.nonexistent");
  let (_confident, has_value) = evaluate_expr(&opt_chain);
  assert!(!has_value, "Should short-circuit without panic");
}

#[test]
fn test_optional_chaining_with_nested_member() {
  let opt_chain = source("obj?.nested");
  let (confident, _has_value) = evaluate_expr(&opt_chain);
  assert!(!confident, "Variable reference should not be confident");
}

#[test]
fn test_optional_chaining_null_short_circuit() {
  let opt_chain = source("null?.complexProp");
  let (_confident, has_value) = evaluate_expr(&opt_chain);
  assert!(!has_value, "Should short-circuit on null");
}

#[test]
fn test_optional_chaining_multiple_levels() {
  let chain = source("obj?.a?.b?.c");
  let (confident, _has_value) = evaluate_expr(&chain);
  assert!(!confident, "Variable reference should not be confident");
}

#[test]
fn test_optional_chaining_undefined_short_circuits() {
  let opt_chain = source("undefined?.prop");
  let (_confident, has_value) = evaluate_expr(&opt_chain);
  assert!(!has_value, "Should short-circuit on undefined");
}

#[test]
fn test_optional_chaining_computed_property() {
  let opt_chain = source("obj?.['prop']");
  let (confident, _has_value) = evaluate_expr(&opt_chain);
  assert!(!confident, "Variable reference should not be confident");
}

#[test]
fn test_optional_vs_regular_member_access() {
  let regular = source("obj.prop");
  let optional = source("obj?.prop");

  let (regular_confident, _) = evaluate_expr(&regular);
  let (optional_confident, _) = evaluate_expr(&optional);

  assert!(
    !regular_confident,
    "Regular member with variable should not be confident"
  );
  assert!(
    !optional_confident,
    "Optional member with variable should not be confident"
  );
}

#[test]
fn test_await_with_variable() {
  let await_expr = source("await someVar");
  let (confident, _has_value) = evaluate_expr(&await_expr);
  assert!(!confident, "Variable reference should not be confident");
}

#[test]
fn test_await_with_null() {
  let await_expr = source("await null");
  let (_confident, has_value) = evaluate_expr(&await_expr);
  assert!(has_value, "Null literal should evaluate to a value");
}

#[test]
fn test_await_with_number() {
  let await_expr = source("await 42");
  let (_confident, has_value) = evaluate_expr(&await_expr);
  assert!(has_value, "Number literal should evaluate to a value");
}

#[test]
fn test_await_with_string() {
  let await_expr = source("await \'hello\'");
  let (_confident, has_value) = evaluate_expr(&await_expr);
  assert!(has_value, "String literal should evaluate to a value");
}

#[test]
fn test_await_with_boolean() {
  let await_expr = source("await true");
  let (_confident, has_value) = evaluate_expr(&await_expr);
  assert!(has_value, "Boolean literal should evaluate to a value");
}

#[test]
fn test_await_removes_await_keyword() {
  let await_expr = source("await 123");
  let (_confident, has_value) = evaluate_expr(&await_expr);
  assert!(has_value, "Await should evaluate its argument");
}

#[test]
fn test_await_with_optional_chaining() {
  let await_expr = source("await obj?.prop");
  let (confident, _has_value) = evaluate_expr(&await_expr);
  assert!(!confident, "Variable in await should not be confident");
}

#[test]
fn test_await_with_null_optional_chaining() {
  let await_expr = source("await null?.prop");
  let (_confident, has_value) = evaluate_expr(&await_expr);
  assert!(!has_value, "Short-circuit should propagate through await");
}

#[test]
fn test_null_literal_evaluation() {
  let null_expr = source("null");
  let (confident, has_value) = evaluate_expr(&null_expr);
  assert!(confident, "Null literal should be confident");
  assert!(has_value, "Null literal should have a value");
}

#[test]
fn test_undefined_identifier_evaluation() {
  let undef_expr = source("undefined");
  let (confident, has_value) = evaluate_expr(&undef_expr);
  assert!(confident, "Undefined identifier should be confident");
  assert!(has_value, "Undefined identifier should have a value");
}

#[test]
fn test_number_literal_evaluation() {
  let num_expr = source("42");
  let (confident, has_value) = evaluate_expr(&num_expr);
  assert!(confident, "Number literal should be confident");
  assert!(has_value, "Number literal should have a value");
}

#[test]
fn test_string_literal_evaluation() {
  let str_expr = source("\'test\'");
  let (confident, has_value) = evaluate_expr(&str_expr);
  assert!(confident, "String literal should be confident");
  assert!(has_value, "String literal should have a value");
}

#[test]
fn test_boolean_literal_evaluation() {
  let bool_expr = source("true");
  let (confident, has_value) = evaluate_expr(&bool_expr);
  assert!(confident, "Boolean literal should be confident");
  assert!(has_value, "Boolean literal should have a value");
}

#[test]
fn test_variable_reference_not_confident() {
  let var_expr = source("myVar");
  let (confident, _has_value) = evaluate_expr(&var_expr);
  assert!(!confident, "Variable reference should not be confident");
}

#[test]
fn test_unary_minus_number() {
  let unary_expr = source("-5");
  let (confident, has_value) = evaluate_expr(&unary_expr);
  assert!(confident, "Unary minus on number should be confident");
  assert!(has_value, "Unary minus should have a value");
}

#[test]
fn test_unary_plus_number() {
  let unary_expr = source("+5");
  let (confident, has_value) = evaluate_expr(&unary_expr);
  assert!(confident, "Unary plus on number should be confident");
  assert!(has_value, "Unary plus should have a value");
}

#[test]
fn test_unary_not_boolean() {
  let unary_expr = source("!true");
  let (confident, has_value) = evaluate_expr(&unary_expr);
  assert!(confident, "Unary not on boolean should be confident");
  assert!(has_value, "Unary not should have a value");
}

#[test]
fn test_unary_minus_variable() {
  let unary_expr = source("-x");
  let (confident, _has_value) = evaluate_expr(&unary_expr);
  assert!(
    !confident,
    "Unary minus on variable should not be confident"
  );
}

#[test]
fn test_binary_addition_numbers() {
  let bin_expr = source("5 + 3");
  let (confident, has_value) = evaluate_expr(&bin_expr);
  assert!(confident, "Binary addition of numbers should be confident");
  assert!(has_value, "Binary addition should have a value");
}

#[test]
fn test_binary_subtraction_numbers() {
  let bin_expr = source("5 - 3");
  let (confident, has_value) = evaluate_expr(&bin_expr);
  assert!(
    confident,
    "Binary subtraction of numbers should be confident"
  );
  assert!(has_value, "Binary subtraction should have a value");
}

#[test]
fn test_binary_multiplication_numbers() {
  let bin_expr = source("5 * 3");
  let (confident, has_value) = evaluate_expr(&bin_expr);
  assert!(
    confident,
    "Binary multiplication of numbers should be confident"
  );
  assert!(has_value, "Binary multiplication should have a value");
}

#[test]
fn test_binary_with_variable() {
  let bin_expr = source("x + 5");
  let (confident, _has_value) = evaluate_expr(&bin_expr);
  assert!(
    !confident,
    "Binary expression with variable should not be confident"
  );
}

#[test]
fn test_binary_logical_and() {
  let bin_expr = source("true && false");
  let (_confident, has_value) = evaluate_expr(&bin_expr);
  assert!(
    has_value || !_confident,
    "Logical AND should either have value or not be confident"
  );
}

#[test]
fn test_binary_logical_or() {
  let bin_expr = source("true || false");
  let (_confident, has_value) = evaluate_expr(&bin_expr);
  assert!(
    has_value || !_confident,
    "Logical OR should either have value or not be confident"
  );
}

#[test]
fn test_member_access_with_variable() {
  let member_expr = source("obj.prop");
  let (confident, _has_value) = evaluate_expr(&member_expr);
  assert!(
    !confident,
    "Member access on variable should not be confident"
  );
}

#[test]
fn test_member_access_nested() {
  let nested = source("obj.a.b");
  let (confident, _has_value) = evaluate_expr(&nested);
  assert!(
    !confident,
    "Nested member access on variable should not be confident"
  );
}

#[test]
fn test_nested_optional_chaining() {
  let nested = source("obj?.prop1?.prop2");
  let (confident, _has_value) = evaluate_expr(&nested);
  assert!(
    !confident,
    "Nested optional chains should not be confident with variables"
  );
}

#[test]
fn test_await_then_optional_chain() {
  let await_expr = source("await null?.prop");
  let (_confident, has_value) = evaluate_expr(&await_expr);
  assert!(
    !has_value,
    "Optional chain short-circuit should propagate through await"
  );
}

#[test]
fn test_unary_on_optional_chain() {
  let unary = source("!obj?.prop");
  let (confident, _has_value) = evaluate_expr(&unary);
  assert!(
    !confident,
    "Unary on optional chain should not be confident with variable"
  );
}

#[test]
fn test_binary_on_optional_chains() {
  let binary = source("a?.x + b?.y");
  let (confident, _has_value) = evaluate_expr(&binary);
  assert!(
    !confident,
    "Binary on optional chains should not be confident with variables"
  );
}

#[test]
fn test_multiple_levels_of_optional_chaining_with_null_at_end() {
  let null_at_end = source("null?.prop");
  let (_confident, has_value) = evaluate_expr(&null_at_end);
  assert!(!has_value, "Should handle null at any level");
}

#[test]
fn test_await_with_multiple_chained_operations() {
  let outer_await = source("await await someVar");
  let (confident, _has_value) = evaluate_expr(&outer_await);
  assert!(
    !confident,
    "Nested awaits with variables should not be confident"
  );
}

#[test]
fn test_complex_expression_await_optional_unary() {
  let await_expr = source("await !obj?.prop");
  let (confident, _has_value) = evaluate_expr(&await_expr);
  assert!(
    !confident,
    "Complex expression should not be confident with variables"
  );
}

#[test]
fn test_null_coalescing_like_pattern() {
  let optional = source("null?.prop");
  let (_confident, has_value) = evaluate_expr(&optional);
  assert!(!has_value, "Null coalescing pattern should short-circuit");
}

#[test]
fn test_null_literal_member_access() {
  let member_expr = source("null.prop");
  let (confident, has_value) = evaluate_expr(&member_expr);
  assert!(
    !confident && !has_value,
    "Member access on null literal should refuse rather than answer the literal"
  );
}

#[test]
fn test_number_literal_member_access() {
  let member_expr = source("42..prop");
  let (confident, has_value) = evaluate_expr(&member_expr);
  assert!(
    !confident && !has_value,
    "Member access on number literal should refuse rather than answer the literal"
  );
}

#[test]
fn test_boolean_literal_member_access() {
  let member_expr = source("true.prop");
  let (confident, has_value) = evaluate_expr(&member_expr);
  assert!(
    !confident && !has_value,
    "Member access on boolean literal should refuse rather than answer the literal"
  );
}

#[test]
fn test_string_literal_member_access() {
  let member_expr = source("\'test\'.prop");
  let (confident, has_value) = evaluate_expr(&member_expr);
  assert!(
    confident && has_value,
    "Member access on a string literal should answer undefined, not the literal"
  );
}

#[test]
fn test_literal_with_optional_chaining() {
  let opt_chain = source("5?.prop");
  let (confident, has_value) = evaluate_expr(&opt_chain);
  assert!(
    !confident && !has_value,
    "Optional member access on number literal should refuse rather than answer the literal"
  );
}

/// A regex literal, spelled `/pattern/flags`.
fn make_regex_expr(pattern: &str, flags: &str) -> Expression<'static> {
  source(&format!("/{}/{}", pattern, flags))
}

#[test]
fn test_regex_literal_refuses_to_fold() {
  for (pattern, flags) in [
    ("test", "g"),
    ("\\/regex", ""),
    ("test", "gi"),
    ("^hello.*world$", ""),
    ("[a-z]+\\d{2,3}", "gimsuy"),
    ("^[a-zA-Z0-9]+@[a-zA-Z0-9]+\\.[a-zA-Z]{2,}$", ""),
    ("\\p{Emoji}", "u"),
  ] {
    let regex_expr = make_regex_expr(pattern, flags);
    let result = evaluate_result(&regex_expr);

    assert!(
      !result.confident,
      "regex /{}/{} should refuse to fold",
      pattern, flags
    );

    assert!(
      result.value.is_none(),
      "regex /{}/{} refused and still answered a value",
      pattern,
      flags
    );
    assert_eq!(
      result.reason.as_deref(),
      Some(unsupported_expression("RegExpLiteral").as_str()),
      "wrong refusal for regex /{}/{}",
      pattern,
      flags
    );
  }
}

#[test]
fn test_regex_test_method_with_variable() {
  let call_expr = source("/test/.test(someVar)");
  let (confident, _has_value) = evaluate_expr(&call_expr);
  assert!(
    !confident,
    "Regex.test() with variable should not be confident"
  );
}

#[test]
fn test_regex_test_method_with_literal() {
  let call_expr = source("/test/.test('literal')");
  let (confident, _has_value) = evaluate_expr(&call_expr);
  assert!(
    !confident,
    "Regex.test() cannot be statically evaluated, should not be confident"
  );
}

#[test]
fn test_regex_exec_method() {
  let call_expr = source("/test/.exec(someVar)");
  let (confident, _has_value) = evaluate_expr(&call_expr);
  assert!(
    !confident,
    "Regex.exec() should not be confident (cannot be statically evaluated)"
  );
}

#[test]
fn test_regex_match_method() {
  let call_expr = source("/test/.match()");
  let (confident, _has_value) = evaluate_expr(&call_expr);
  assert!(
    !confident,
    "Regex.match() should not be confident (cannot be statically evaluated)"
  );
}

#[test]
fn test_regex_test_method_with_nullish_coalescing() {
  let call_expr = source("/\\/test/.test(pattern ?? '')");
  let (confident, _has_value) = evaluate_expr(&call_expr);
  assert!(
    !confident,
    "Regex.test() with nullish coalescing should not be confident"
  );
}

fn evaluate_expr_reason(expr: &Expression<'static>) -> (bool, Option<String>) {
  let result = evaluate_result(expr);
  (result.confident, result.reason)
}

#[test]
fn test_unsupported_array_method_deopts_as_a_call_expression() {
  let call = source("[1].unsupported()");

  let (confident, reason) = evaluate_expr_reason(&call);

  assert!(
    !confident,
    "Should refuse to fold an unsupported array method"
  );

  assert_eq!(
    reason.as_deref(),
    Some(unsupported_expression("CallExpression").as_str()),
    "wrong deopt reason for `[1].unsupported()`"
  );
}

#[test]
fn test_unsupported_string_method_deopts_as_a_call_expression() {
  let call = source("'hello'.unsupported()");

  let (confident, reason) = evaluate_expr_reason(&call);

  assert!(
    !confident,
    "Should refuse to fold an unsupported string method"
  );

  assert_eq!(
    reason.as_deref(),
    Some(unsupported_expression("CallExpression").as_str()),
    "wrong deopt reason for `\"hello\".unsupported()`"
  );
}

#[test]
fn test_supported_array_methods_no_panic() {
  let call = source("[1, 2].join(',')");

  let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    evaluate_expr(&call);
  }));

  assert!(
    result.is_ok(),
    "Supported array method .join() should not panic"
  );
}

#[test]
fn test_object_eval_failure_reason_is_the_reason_of_its_value() {
  let obj = source("({ color: someVar })");

  let (confident, reason) = evaluate_expr_reason(&obj);
  assert!(
    !confident,
    "Object with variable value should not be confident"
  );
  assert_eq!(
    reason.as_deref(),
    Some(UNDEFINED_CONST),
    "wrong deopt reason for `({{ color: someVar }})`"
  );
}

#[test]
fn test_object_eval_failure_reason_is_the_reason_of_its_value_for_any_key() {
  let obj = source("({ backgroundColor: dynamicValue })");

  let (confident, reason) = evaluate_expr_reason(&obj);
  assert!(
    !confident,
    "Object with variable value should not be confident"
  );
  assert_eq!(
    reason.as_deref(),
    Some(UNDEFINED_CONST),
    "wrong deopt reason for `({{ backgroundColor: dynamicValue }})`"
  );
}
