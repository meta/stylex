use crate::evaluate_result_value::EvaluateResultValue;

#[test]
fn serializes_null_as_json_null() {
  let json = match serde_json::to_string(&EvaluateResultValue::Null) {
    Ok(json) => json,
    Err(error) => panic!("failed to serialize null evaluate result: {error}"),
  };

  assert_eq!(json, "null");
}

#[test]
fn deserializes_json_null_as_null() {
  let value = match serde_json::from_str::<EvaluateResultValue>("null") {
    Ok(value) => value,
    Err(error) => panic!("failed to deserialize null evaluate result: {error}"),
  };

  assert_eq!(value, EvaluateResultValue::Null);
}

mod string_key {}

mod accessors {
  use stylex_utils::collections::FxIndexMap as IndexMap;
  use stylex_oxc_ast::ast::{Expression, ObjectProperty};
  use stylex_utils::hash::ExprKey;

  use crate::tests::prelude::{expr_ref, string_expr};
  use crate::{evaluate_result_value::EvaluateResultValue, theme_ref::ThemeRef};

  fn first_property(object: &'static Expression<'static>) -> &'static ObjectProperty<'static> {
    let Expression::ObjectExpression(object) = object else {
      panic!("the fixture is not an object: {object:?}");
    };
    match object.properties.first() {
      Some(stylex_oxc_ast::ast::ObjectPropertyKind::ObjectProperty(prop)) => prop,
      other => panic!("the fixture does not start with a property: {other:?}"),
    }
  }

  fn every_readable_variant() -> Vec<EvaluateResultValue<'static>> {
    let mut map: IndexMap<ExprKey<'static>, Vec<&'static ObjectProperty<'static>>> =
      IndexMap::default();

    map.insert(
      ExprKey::new(expr_ref("base")),
      vec![first_property(expr_ref("{ color: 'red' }"))],
    );

    vec![
      EvaluateResultValue::Null,
      EvaluateResultValue::Expr(Box::leak(Box::new(string_expr("red")))),
      EvaluateResultValue::Vec(vec![EvaluateResultValue::Null]),
      EvaluateResultValue::Map(map),
      EvaluateResultValue::ThemeRef(ThemeRef::new("vars.stylex.js", "vars", "x")),
    ]
  }

  fn count_answering(accessor: impl Fn(&EvaluateResultValue<'static>) -> bool) -> usize {
    every_readable_variant()
      .iter()
      .filter(|value| accessor(value))
      .count()
  }

  #[test]
  fn a_list_answers_its_elements_and_nothing_else_does() {
    let elements = vec![EvaluateResultValue::Null];

    assert_eq!(
      EvaluateResultValue::Vec(elements.clone()).as_vec(),
      Some(&elements)
    );
    assert_eq!(count_answering(|value| value.as_vec().is_some()), 1);
  }

  #[test]
  fn a_theme_reference_answers_itself_and_nothing_else_does() {
    let value = EvaluateResultValue::ThemeRef(ThemeRef::new("vars.stylex.js", "vars", "x"));

    assert_eq!(
      value.as_theme_ref().map(ThemeRef::base_id),
      Some("vars.stylex.js//vars")
    );
    assert_eq!(count_answering(|value| value.as_theme_ref().is_some()), 1);
  }
}

mod when_marker {
  use std::rc::Rc;

  use stylex_types::traits::WhenMarkerValue;

  use crate::tests::prelude::expr_ref;
  use crate::{evaluate_result_value::EvaluateResultValue, theme_ref::ThemeRef};

  fn value(code: &str) -> EvaluateResultValue<'static> {
    EvaluateResultValue::Expr(expr_ref(code))
  }

  fn compiled_marker() -> EvaluateResultValue<'static> {
    value("{ '$$css': true, 'x1marker': true }")
  }

  #[test]
  fn a_literal_marker_is_read_as_written() {
    assert_eq!(value("'x1marker'").as_str_value(), Some("x1marker"));
  }

  #[test]
  fn an_object_without_the_compiled_flag_names_no_marker() {
    assert_eq!(value("{ 'x1marker': true }").first_css_key(), None);
  }

  #[test]
  fn shapes_a_compiled_object_never_carries_are_stepped_over() {
    let object = value("{ ...base, '$$css': true, shorthand, [computed]: true, 'x1marker': true }");

    assert_eq!(object.first_css_key(), Some("x1marker"));
  }

  #[test]
  fn an_evaluated_value_never_carries_a_class_name_prefix() {
    for value in [
      EvaluateResultValue::Null,
      value("'x1marker'"),
      compiled_marker(),
      EvaluateResultValue::ThemeRef(ThemeRef::new("markers.stylex.js", "marker", "x")),
    ] {
      assert_eq!(value.class_name_prefix(), None);
    }
  }

  #[test]
  fn an_env_object_answers_no_marker_question() {
    let value = EvaluateResultValue::EnvObject(Rc::new(indexmap::IndexMap::default()));

    assert_eq!(value.as_str_value(), None);
    assert!(!value.is_proxy());
    assert_eq!(value.as_proxy_string(), None);
    assert_eq!(value.first_css_key(), None);
  }
}
