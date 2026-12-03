use std::rc::Rc;
use stylex_utils::collections::FxIndexMap as IndexMap;

use stylex_oxc_ast::{
  CloneKeep, DUMMY_SP,
  ast::{Argument, CallExpression, Expression, MemberExpression},
  span::{GetSpanMut, Span},
  testing::test_allocator,
};

use stylex_ast::ast::convertors::create_number_expr;
use stylex_ast::ast::factories::{
  arena_box, create_call_expr, create_expr_or_spread, create_ident, create_member_call_expr,
  create_static_member_expr,
};
use stylex_types::enums::data_structures::injectable_style::InjectableStyleKind;
use stylex_types::structures::injectable_style::InjectableStyle;

use crate::state_manager::StateManager;
use crate::tests::prelude::{builder, object_expr, test_state as state};
use crate::types::InjectableStylesMap;

fn ident_expr(name: &str) -> Expression<'static> {
  let b = builder();
  Expression::Identifier(arena_box(b, create_ident(b, name)))
}

fn member(object: &str, property: &str) -> MemberExpression<'static> {
  create_static_member_expr(builder(), ident_expr(object), property)
}

fn member_at(object: &str, property: &str, span: Span) -> MemberExpression<'static> {
  let mut member = member(object, property);
  *member.span_mut() = span;
  member
}

fn copy(member: &MemberExpression<'static>) -> MemberExpression<'static> {
  member.clone_keep(test_allocator())
}

fn number_arg(value: f64) -> Argument<'static> {
  create_expr_or_spread(create_number_expr(builder(), value))
}

fn call_of(callee: Expression<'static>, args: Vec<Argument<'static>>) -> CallExpression<'static> {
  create_call_expr(builder(), callee, args)
}

fn member_call(
  object: &str,
  property: &str,
  args: Vec<Argument<'static>>,
) -> CallExpression<'static> {
  create_member_call_expr(builder(), member(object, property), args)
}

fn plain_call(name: &str) -> CallExpression<'static> {
  call_of(ident_expr(name), vec![])
}

fn call_expr(call: CallExpression<'static>) -> Expression<'static> {
  Expression::CallExpression(arena_box(builder(), call))
}

fn one_style() -> InjectableStylesMap {
  let mut styles: InjectableStylesMap = IndexMap::default();

  styles.insert(
    "x1e2nbdu".into(),
    Rc::new(InjectableStyleKind::Regular(InjectableStyle {
      ltr: ".x1e2nbdu{color:red}".to_string(),
      rtl: None,
      priority: Some(3000.0),
    })),
  );

  styles
}

fn replace(
  state: &mut StateManager<'static>,
  call: &CallExpression<'static>,
  ast: &Expression<'static>,
) {
  state.register_styles(call, &one_style(), ast, None);
}

#[test]
fn a_member_that_is_a_callee_is_recognised() {
  let mut state = state();

  state.add_call_expression(&member_call("stylex", "create", vec![]));

  assert!(state.is_member_call_callee(&member("stylex", "create")));
}

#[test]
fn a_member_nothing_calls_is_not_a_callee() {
  let mut state = state();

  state.add_call_expression(&member_call("stylex", "create", vec![]));

  assert!(!state.is_member_call_callee(&member("stylex", "props")));
  assert!(!state.is_member_call_callee(&member("other", "create")));
}

#[test]
fn a_call_on_a_bare_name_records_no_member() {
  let mut state = state();

  state.add_call_expression(&plain_call("create"));

  assert!(!state.is_member_call_callee(&member("stylex", "create")));
}

#[test]
fn a_callee_is_recognised_wherever_the_call_was_written() {
  let mut state = state();
  let mut call = member_call("stylex", "create", vec![]);

  call.span = Span::new(10, 30);
  state.add_call_expression(&call);

  assert!(state.is_member_call_callee(&member("stylex", "create")));
}

#[test]
fn callee_sites_distinguish_an_earlier_value_read_from_a_later_call() {
  let mut state = state();
  let value_read = member_at("env", "double", Span::new(10, 20));
  let callee = member_at("env", "double", Span::new(30, 40));
  let mut call = call_of(Expression::from(copy(&callee)), vec![number_arg(3.0)]);
  call.span = Span::new(30, 43);
  state.add_call_expression(&call);
  assert!(
    !state.is_member_call_callee(&value_read),
    "a stored callback value is not this later callee"
  );
  assert!(state.is_member_call_callee(&callee));
  assert!(
    !state.is_member_call_callee(&member("env", "double")),
    "generated DUMMY must not alias an authored site"
  );
}

#[test]
fn callee_sites_equal_calls_at_distinct_spans_release_only_their_own_site() {
  let mut state = state();
  let first_member = member_at("env", "double", Span::new(10, 20));
  let second_member = member_at("env", "double", Span::new(30, 40));
  let mut first = call_of(Expression::from(copy(&first_member)), vec![number_arg(3.0)]);
  first.span = Span::new(10, 23);
  let mut second = call_of(
    Expression::from(copy(&second_member)),
    vec![number_arg(3.0)],
  );
  second.span = Span::new(30, 43);
  state.add_call_expression(&first);
  state.add_call_expression(&second);
  assert!(state.is_member_call_callee(&first_member));
  assert!(state.is_member_call_callee(&second_member));
  replace(&mut state, &first, &object_expr());
  assert!(!state.is_member_call_callee(&first_member));
  assert!(state.is_member_call_callee(&second_member));
  replace(&mut state, &second, &object_expr());
  assert!(!state.is_member_call_callee(&second_member));
}

#[test]
fn callee_sites_unrecorded_equal_call_cannot_release_a_recorded_site() {
  let mut state = state();
  let mut recorded = member_call("env", "double", vec![number_arg(3.0)]);
  recorded.span = Span::new(10, 23);
  state.add_call_expression(&recorded);
  let mut unrecorded = recorded.clone_keep(test_allocator());
  unrecorded.span = Span::new(30, 43);
  replace(&mut state, &unrecorded, &object_expr());
  assert!(state.is_member_call_callee(&member("env", "double")));
}

#[test]
fn a_shared_callee_lives_until_its_last_call_is_replaced() {
  let mut state = state();
  let first = member_call("stylex", "create", vec![number_arg(1.0)]);
  let second = member_call("stylex", "create", vec![number_arg(2.0)]);

  state.add_call_expression(&first);
  state.add_call_expression(&second);

  replace(&mut state, &first, &object_expr());

  assert!(
    state.is_member_call_callee(&member("stylex", "create")),
    "the second call still holds the callee"
  );

  replace(&mut state, &second, &object_expr());

  assert!(!state.is_member_call_callee(&member("stylex", "create")));
}

#[test]
fn recording_one_call_twice_still_leaves_one_call() {
  let mut state = state();
  let call = member_call("stylex", "create", vec![]);

  state.add_call_expression(&call);
  state.add_call_expression(&call);

  replace(&mut state, &call, &object_expr());

  assert!(!state.is_member_call_callee(&member("stylex", "create")));
}

#[test]
fn replacing_a_call_with_a_call_records_the_new_callee() {
  let mut state = state();
  let call = member_call("stylex", "create", vec![]);

  state.add_call_expression(&call);
  replace(
    &mut state,
    &call,
    &call_expr(member_call("runtime", "inject", vec![])),
  );

  assert!(!state.is_member_call_callee(&member("stylex", "create")));
  assert!(state.is_member_call_callee(&member("runtime", "inject")));
}

#[test]
fn replacing_a_call_the_index_never_held_changes_nothing() {
  let mut state = state();
  let recorded = member_call("stylex", "create", vec![]);

  state.add_call_expression(&recorded);
  replace(
    &mut state,
    &member_call("stylex", "props", vec![]),
    &object_expr(),
  );

  assert!(state.is_member_call_callee(&member("stylex", "create")));
}

#[test]
fn a_member_read_off_a_call_is_a_callee_too() {
  let mut state = state();
  let nested = create_static_member_expr(builder(), call_expr(plain_call("factory")), "create");

  state.add_call_expression(&call_of(Expression::from(copy(&nested)), vec![]));

  assert!(state.is_member_call_callee(&nested));
}

#[test]
fn a_callee_held_by_a_thousand_calls_survives_all_but_the_last() {
  let mut state = state();
  let calls: Vec<CallExpression<'static>> = (0..1_000)
    .map(|index| member_call("stylex", "create", vec![number_arg(f64::from(index))]))
    .collect();

  for call in &calls {
    state.add_call_expression(call);
  }

  for call in &calls[..999] {
    replace(&mut state, call, &object_expr());
    assert!(state.is_member_call_callee(&member("stylex", "create")));
  }

  replace(&mut state, &calls[999], &object_expr());

  assert!(!state.is_member_call_callee(&member("stylex", "create")));
}

#[test]
fn a_call_on_super_records_no_member() {
  let mut state = state();

  state.add_call_expression(&call_of(Expression::new_super(DUMMY_SP, builder()), vec![]));

  assert!(!state.is_member_call_callee(&member("stylex", "create")));
}

#[test]
fn releasing_one_callee_leaves_every_other_one_alone() {
  let mut state = state();
  let created = member_call("stylex", "create", vec![number_arg(1.0)]);
  let spent = member_call("stylex", "props", vec![number_arg(2.0)]);

  state.add_call_expression(&created);
  state.add_call_expression(&spent);

  replace(&mut state, &created, &object_expr());

  assert!(!state.is_member_call_callee(&member("stylex", "create")));
  assert!(
    state.is_member_call_callee(&member("stylex", "props")),
    "releasing one callee forgot another"
  );
}

#[test]
fn a_callee_released_a_second_time_stays_forgotten() {
  let mut state = state();
  let call = member_call("stylex", "create", vec![]);

  state.add_call_expression(&call);

  replace(&mut state, &call, &object_expr());
  replace(&mut state, &call, &object_expr());

  assert!(!state.is_member_call_callee(&member("stylex", "create")));

  state.add_call_expression(&call);

  assert!(
    state.is_member_call_callee(&member("stylex", "create")),
    "a second release left a count the next call could not raise"
  );
}
