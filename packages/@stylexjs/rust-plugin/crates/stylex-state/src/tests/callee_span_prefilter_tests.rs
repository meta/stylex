use super::CallExpressionState;
use stylex_oxc_ast::{
  CloneKeep, DUMMY_SP,
  allocator::Allocator,
  ast::{CallExpression, Expression, MemberExpression},
  span::Span,
  testing::{parse_expr, test_allocator},
};

fn member_named(name: &str, span: Span) -> MemberExpression<'static> {
  let mut member = parse_expr(&format!("env.{name}")).into_member_expression();
  match &mut member {
    MemberExpression::StaticMemberExpression(member) => member.span = span,
    other => panic!("the fixture is not a static member: {other:?}"),
  }
  member
}

fn member(span: Span) -> MemberExpression<'static> {
  member_named("method", span)
}

fn call(
  allocator: &'static Allocator,
  member: &MemberExpression<'static>,
  span: Span,
) -> CallExpression<'static> {
  let Expression::CallExpression(call) = parse_expr("env.method()") else {
    panic!("the fixture is not a call");
  };
  let mut call = call.unbox();
  call.span = span;
  call.callee = Expression::from(member.clone_keep(allocator));
  call
}

#[test]
fn callee_span_prefilter_skips_hashing_an_unrecorded_real_site() {
  let allocator = test_allocator();
  let mut index = CallExpressionState::default();
  let actual = member(Span::new(10, 20));
  index.add_call_expression(allocator, &call(allocator, &actual, Span::new(10, 22)));
  let read = member(Span::new(30, 40));
  for _ in 0..100 {
    assert!(!index.is_member_callee(&read));
  }
  assert_eq!(
    index.member_hash_queries.get(),
    0,
    "ordinary member reads must not hash their subtrees"
  );
  assert!(index.is_member_callee(&actual));
  assert_eq!(
    index.member_hash_queries.get(),
    1,
    "candidate sites still confirm structural identity"
  );
}

#[test]
fn callee_span_prefilter_generated_members_keep_structural_confirmation() {
  let allocator = test_allocator();
  let mut index = CallExpressionState::default();
  let generated = member(DUMMY_SP);
  index.add_call_expression(allocator, &call(allocator, &generated, DUMMY_SP));
  assert!(index.is_member_callee(&generated));
  assert_eq!(index.member_hash_queries.get(), 1);
  let different = member_named("other", DUMMY_SP);
  assert!(!index.is_member_callee(&different));
}

#[test]
fn callee_span_prefilter_forgets_a_replaced_real_site() {
  let allocator = test_allocator();
  let mut index = CallExpressionState::default();
  let actual = member(Span::new(10, 20));
  let call = call(allocator, &actual, Span::new(10, 22));
  index.add_call_expression(allocator, &call);
  index.replace_call_expression(allocator, &call, &parse_expr("result"));
  assert!(!index.is_member_callee(&actual));
  assert_eq!(
    index.member_hash_queries.get(),
    0,
    "removed site must disappear from the prefilter"
  );
}
