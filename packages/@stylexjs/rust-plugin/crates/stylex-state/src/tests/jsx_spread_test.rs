use stylex_oxc_ast::{
  CloneKeep,
  ast::{Argument, CallExpression, Expression, JSXAttributeItem, JSXAttributeValue, JSXElement},
  span::Span,
  testing::{parse_expr, test_allocator},
};

use stylex_ast::ast::factories::{
  arena_box, create_ident, create_ident_call_expr, create_string_expr_or_spread,
};

use crate::tests::prelude::{builder, test_state as state};

fn string_arg(value: &str) -> Argument<'static> {
  create_string_expr_or_spread(builder(), value)
}

fn props_call(args: Vec<Argument<'static>>) -> CallExpression<'static> {
  create_ident_call_expr(builder(), "props", args)
}

/// The call as an expression, a copy that keeps its spans and contexts.
fn call_expr(call: &CallExpression<'static>) -> Expression<'static> {
  Expression::CallExpression(arena_box(builder(), call.clone_keep(test_allocator())))
}

fn ident_expr(name: &str) -> Expression<'static> {
  let b = builder();
  Expression::Identifier(arena_box(b, create_ident(b, name)))
}

fn class_name_attr(value: &str) -> Vec<&'static JSXAttributeItem<'static>> {
  let Expression::JSXElement(element) = parse_expr(&format!("<a className=\"{value}\" />")) else {
    panic!("the fixture is not an element");
  };
  let element: &'static JSXElement<'static> = test_allocator().alloc(element.unbox());
  element.opening_element.attributes.iter().collect()
}

fn class_names<'b>(attrs: &'b [&'static JSXAttributeItem<'static>]) -> Vec<&'b str> {
  attrs
    .iter()
    .filter_map(|attr| match attr {
      JSXAttributeItem::Attribute(attr) => match &attr.value {
        Some(JSXAttributeValue::StringLiteral(value)) => value.value.as_str(),
        _ => None,
      },
      JSXAttributeItem::SpreadAttribute(_) => None,
    })
    .collect()
}

#[test]
fn a_seeded_spread_is_known_and_has_no_replacement_yet() {
  let mut state = state();
  let call = props_call(vec![string_arg("styles")]);
  let expr = call_expr(&call);

  assert!(!state.has_jsx_spread_call(&call));
  assert_eq!(state.jsx_spread_replacement(&expr).map(<[_]>::len), None);

  state.seed_jsx_spread_expr(&expr);

  assert!(state.has_jsx_spread_call(&call));
  assert_eq!(state.jsx_spread_replacement(&expr).map(<[_]>::len), Some(0));
}

#[test]
fn the_attributes_a_spread_became_are_answered_back() {
  let mut state = state();
  let call = props_call(vec![string_arg("styles")]);
  let expr = call_expr(&call);

  state.seed_jsx_spread_expr(&expr);

  assert!(state.set_jsx_spread_replacement(&call, class_name_attr("x1e2nbdu")));

  let Some(attrs) = state.jsx_spread_replacement(&expr) else {
    panic!("the recorded attributes were not answered");
  };

  assert_eq!(class_names(attrs), vec!["x1e2nbdu"]);
}

#[test]
fn attributes_for_a_spread_that_was_never_seeded_are_refused() {
  let mut state = state();
  let call = props_call(vec![string_arg("styles")]);

  assert!(!state.set_jsx_spread_replacement(&call, class_name_attr("x1e2nbdu")));
  assert_eq!(
    state
      .jsx_spread_replacement(&call_expr(&call))
      .map(<[_]>::len),
    None
  );
}

#[test]
fn a_real_call_does_not_match_a_generated_spread() {
  let mut state = state();
  let seeded = props_call(vec![string_arg("styles")]);
  let mut ordinary = seeded.clone_keep(test_allocator());
  ordinary.span = Span::new(100, 200);
  state.seed_jsx_spread_expr(&call_expr(&seeded));
  assert!(!state.has_jsx_spread_call(&ordinary));
  assert!(!state.set_jsx_spread_replacement(&ordinary, class_name_attr("x1e2nbdu")));
  assert_eq!(
    state
      .jsx_spread_replacement(&call_expr(&ordinary))
      .map(<[_]>::len),
    None
  );
}

#[test]
fn equal_authored_spreads_at_different_sites_keep_distinct_replacements() {
  let mut state = state();
  let mut first = props_call(vec![string_arg("styles")]);
  first.span = Span::new(10, 20);
  let mut second = first.clone_keep(test_allocator());
  second.span = Span::new(30, 40);
  state.seed_jsx_spread_expr(&call_expr(&first));
  state.seed_jsx_spread_expr(&call_expr(&second));
  assert!(state.set_jsx_spread_replacement(&first, class_name_attr("first-site")));
  assert!(state.set_jsx_spread_replacement(&second, class_name_attr("second-site")));
  assert_eq!(
    state
      .jsx_spread_replacement(&call_expr(&first))
      .map(class_names),
    Some(vec!["first-site"])
  );
  assert_eq!(
    state
      .jsx_spread_replacement(&call_expr(&second))
      .map(class_names),
    Some(vec!["second-site"])
  );
}

#[test]
fn two_different_spreads_keep_their_own_attributes() {
  let mut state = state();
  let first = props_call(vec![string_arg("base")]);
  let second = props_call(vec![string_arg("variant")]);

  state.seed_jsx_spread_expr(&call_expr(&first));
  state.seed_jsx_spread_expr(&call_expr(&second));

  assert!(state.set_jsx_spread_replacement(&first, class_name_attr("x1base")));
  assert!(state.set_jsx_spread_replacement(&second, class_name_attr("x1variant")));

  assert_eq!(
    state
      .jsx_spread_replacement(&call_expr(&first))
      .map(class_names),
    Some(vec!["x1base"])
  );
  assert_eq!(
    state
      .jsx_spread_replacement(&call_expr(&second))
      .map(class_names),
    Some(vec!["x1variant"])
  );
}

#[test]
fn seeding_one_spread_twice_records_it_once() {
  let mut state = state();
  let call = props_call(vec![string_arg("styles")]);
  let expr = call_expr(&call);

  state.seed_jsx_spread_expr(&expr);
  state.seed_jsx_spread_expr(&expr);
  assert!(state.set_jsx_spread_replacement(&call, class_name_attr("x1e2nbdu")));

  assert_eq!(
    state.jsx_spread_replacement(&expr).map(class_names),
    Some(vec!["x1e2nbdu"])
  );
}

#[test]
fn an_expression_that_is_not_a_call_is_no_spread_call() {
  let mut state = state();
  let expr = ident_expr("styles");

  state.seed_jsx_spread_expr(&expr);

  assert_eq!(state.jsx_spread_replacement(&expr).map(<[_]>::len), Some(0));
  assert!(!state.has_jsx_spread_call(&props_call(vec![])));
}

#[test]
fn an_unseeded_spread_has_no_attributes() {
  let mut state = state();

  state.seed_jsx_spread_expr(&call_expr(&props_call(vec![string_arg("styles")])));

  assert_eq!(
    state
      .jsx_spread_replacement(&ident_expr("styles"))
      .map(<[_]>::len),
    None
  );
}
