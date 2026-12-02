//! Refusals the compiler makes before it reads a StyleX call.

use stylex_state::{evaluate_result_value::EvaluateResultValue, state_manager::StateManager};

use crate::shared::enums::data_structures::theme_vars::ThemeVars;
use crate::shared::utils::style_validators as plain;
use crate::tests::support::expr;
use crate::transform::value_host::{AstHost, materialized_node, theme_vars_input};

// Each validator is called as the transform calls it: the evaluated value is
// materialized and converted at the value boundary first.

fn assert_valid_keyframes(value: &EvaluateResultValue<'static>, state: &mut StateManager<'static>) {
  let mut host = AstHost::without_functions(state);
  let node = materialized_node(value, &mut host);
  plain::assert_valid_keyframes(node.as_ref(), &mut host);
}

fn assert_valid_position_try(
  value: &EvaluateResultValue<'static>,
  state: &mut StateManager<'static>,
) {
  let mut host = AstHost::without_functions(state);
  let node = materialized_node(value, &mut host);
  plain::assert_valid_position_try(node.as_ref(), &mut host);
}

fn assert_valid_view_transition_class(
  value: &EvaluateResultValue<'static>,
  state: &mut StateManager<'static>,
) {
  let mut host = AstHost::without_functions(state);
  let node = materialized_node(value, &mut host);
  plain::assert_valid_view_transition_class(node.as_ref(), &mut host);
}

fn assert_valid_properties(
  value: &EvaluateResultValue<'static>,
  valid_keys: &[&str],
  message: &str,
  state: &mut StateManager<'static>,
) {
  let mut host = AstHost::without_functions(state);
  let node = materialized_node(value, &mut host);
  plain::assert_valid_properties(node.as_ref(), valid_keys, message, &mut host);
}

fn validate_conditional_styles(
  key_value: &'static stylex_oxc_ast::ast::ObjectProperty<'static>,
  conditions: &[String],
  state: &mut StateManager<'static>,
) {
  let mut host = AstHost::without_functions(state);
  let key_values = host.key_values(&[key_value]);
  plain::validate_conditional_styles(&key_values[0], conditions, &mut host);
}

fn validate_theme_variables(
  value: &EvaluateResultValue<'static>,
  state: &StateManager<'static>,
) -> (String, ThemeVars) {
  let mut state = state.clone();
  let mut host = AstHost::without_functions(&mut state);
  plain::validate_theme_variables(theme_vars_input(value, &mut host))
}

fn folded(code: &str) -> EvaluateResultValue<'static> {
  EvaluateResultValue::Expr(expr(code))
}

#[test]
fn a_keyframe_is_an_object_of_objects() {
  assert_valid_keyframes(
    &folded("{ from: { opacity: 0 }, to: { opacity: 1 } }"),
    &mut StateManager::leaked_default(),
  );
  assert_valid_keyframes(&folded("{}"), &mut StateManager::leaked_default());
}

#[test]
#[should_panic(expected = "Every frame within a keyframes() call must be an object")]
fn refuses_a_keyframe_step_that_is_not_an_object() {
  assert_valid_keyframes(
    &folded("{ from: 'red' }"),
    &mut StateManager::leaked_default(),
  );
}

#[test]
#[should_panic(expected = "keyframes() can only accept an object")]
fn refuses_a_keyframes_argument_that_is_not_an_object() {
  assert_valid_keyframes(&folded("'red'"), &mut StateManager::leaked_default());
}

#[test]
#[should_panic(expected = "Only static values are allowed inside of a keyframes() call.")]
fn refuses_a_keyframes_argument_that_did_not_fold() {
  assert_valid_keyframes(
    &EvaluateResultValue::Null,
    &mut StateManager::leaked_default(),
  );
}

#[test]
fn a_position_try_argument_is_an_object() {
  assert_valid_position_try(&folded("{ top: 0 }"), &mut StateManager::leaked_default());
  assert_valid_view_transition_class(&folded("{}"), &mut StateManager::leaked_default());
}

#[test]
#[should_panic(expected = "positionTry() can only accept an object")]
fn refuses_a_position_try_argument_that_is_not_an_object() {
  assert_valid_position_try(&folded("'red'"), &mut StateManager::leaked_default());
}

#[test]
#[should_panic(expected = "Only static values are allowed inside of a positionTry() call.")]
fn refuses_a_position_try_argument_that_did_not_fold() {
  assert_valid_position_try(
    &EvaluateResultValue::Null,
    &mut StateManager::leaked_default(),
  );
}

#[test]
#[should_panic(expected = "viewTransitionClass() can only accept an object")]
fn refuses_a_view_transition_class_argument_that_is_not_an_object() {
  assert_valid_view_transition_class(&folded("1"), &mut StateManager::leaked_default());
}

#[test]
#[should_panic(expected = "Only static values are allowed inside of a viewTransitionClass() call.")]
fn refuses_a_view_transition_class_argument_that_did_not_fold() {
  assert_valid_view_transition_class(
    &EvaluateResultValue::Null,
    &mut StateManager::leaked_default(),
  );
}

#[test]
fn accepts_only_the_keys_a_call_names() {
  assert_valid_properties(
    &folded("{ top: 0 }"),
    &["top", "left"],
    "only top or left",
    &mut StateManager::leaked_default(),
  );
}

#[test]
#[should_panic(expected = "only top or left")]
fn refuses_a_key_a_call_does_not_name() {
  assert_valid_properties(
    &folded("{ bottom: 0 }"),
    &["top", "left"],
    "only top or left",
    &mut StateManager::leaked_default(),
  );
}

/// The reader beside this one reports a non-object.
#[test]
fn checks_no_key_of_a_value_that_names_none() {
  assert_valid_properties(
    &folded("'red'"),
    &["top"],
    "only top",
    &mut StateManager::leaked_default(),
  );
  assert_valid_properties(
    &EvaluateResultValue::Null,
    &["top"],
    "only top",
    &mut StateManager::leaked_default(),
  );
}

fn first_pair(code: &str) -> &'static stylex_oxc_ast::ast::ObjectProperty<'static> {
  match crate::tests::support::object(code).properties.first() {
    Some(prop) => match stylex_ast::ast::views::as_key_value(prop) {
      Some(key_value) => key_value,
      None => panic!("the fixture {code} holds no key-value pair"),
    },
    None => panic!("the fixture {code} holds no property"),
  }
}

/// A condition holds declarations, a nested condition, or a name resolved later.
#[test]
fn a_condition_holds_a_value_or_a_nested_condition() {
  for code in [
    "{ ':hover': { default: 'red' } }",
    "{ default: 'red' }",
    "{ '@media print': { default: 'red' } }",
    "{ 'var(--x)': 'red' }",
    "{ default: name }",
    "{ default: ['red', 'blue'] }",
  ] {
    validate_conditional_styles(first_pair(code), &[], &mut StateManager::leaked_default());
  }
}

/// The declarations under it would never apply.
#[test]
#[should_panic(expected = "Invalid pseudo or at-rule")]
fn refuses_a_key_that_names_no_condition() {
  validate_conditional_styles(
    first_pair("{ hover: 'red' }"),
    &[],
    &mut StateManager::leaked_default(),
  );
}

/// A condition repeated on one path shadows itself.
#[test]
#[should_panic(expected = "The same pseudo selector or at-rule cannot be used more than once.")]
fn refuses_a_condition_that_is_already_in_the_path() {
  validate_conditional_styles(
    first_pair("{ ':hover': 'red' }"),
    &[":hover".to_owned()],
    &mut StateManager::leaked_default(),
  );
}

#[test]
#[should_panic(expected = "A style value can only contain an array, string or number.")]
fn refuses_a_condition_holding_a_value_that_is_not_a_style_value() {
  validate_conditional_styles(
    first_pair("{ ':hover': () => 1 }"),
    &[],
    &mut StateManager::leaked_default(),
  );
}

/// A group is named by the hash it carries.
#[test]
#[should_panic(expected = "Can only override variables theme created with defineVars().")]
fn refuses_a_theme_target_that_is_not_a_variable_group() {
  validate_theme_variables(&folded("1"), &StateManager::leaked_default());
}

#[test]
#[should_panic(expected = "Can only override variables theme created with defineVars().")]
fn refuses_a_theme_target_that_carries_no_group_hash() {
  validate_theme_variables(&folded("{ color: 'red' }"), &StateManager::leaked_default());
}

#[test]
#[should_panic(expected = "Can only override variables theme created with defineVars().")]
fn refuses_a_group_hash_that_is_empty() {
  validate_theme_variables(
    &folded("{ __varGroupHash__: '' }"),
    &StateManager::leaked_default(),
  );
}

#[test]
#[should_panic(expected = "Can only override variables theme created with defineVars().")]
fn refuses_a_group_hash_that_did_not_fold() {
  validate_theme_variables(
    &folded("{ __varGroupHash__: name }"),
    &StateManager::leaked_default(),
  );
}

#[test]
fn reads_the_group_hash_a_theme_target_carries() {
  let (group_name, theme_vars) = validate_theme_variables(
    &folded("{ __varGroupHash__: 'x568ih9', color: 'var(--xcolour)' }"),
    &StateManager::leaked_default(),
  );

  assert_eq!(group_name, "x568ih9");

  match theme_vars {
    ThemeVars::Object(key_values) => assert_eq!(key_values.len(), 2),
    ThemeVars::Group(_) => panic!("an object names its own variables"),
  }
}
