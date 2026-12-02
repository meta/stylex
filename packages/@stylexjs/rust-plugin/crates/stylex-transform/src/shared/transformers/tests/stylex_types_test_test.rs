#[cfg(test)]
mod class_methods {

  use stylex_oxc_ast::{
    AstBuilder, ast::Expression as Expr, print::expression_text, span::ContentEq,
  };

  use crate::shared::transformers::stylex_types::FN_MAP;
  use crate::tests::support::builder;
  use stylex_ast::ast::factories::{create_object_expression, create_string_key_value_prop};
  use stylex_enums::value_with_default::ValueWithDefault;

  fn assert_type_factory(syntax: &str, value: ValueWithDefault, expected_value: &str) {
    let angle = FN_MAP.get(syntax).unwrap();
    let b = builder();

    let result: Expr = angle(value).to_expr(&b);
    let expected = type_factory(&b, syntax, expected_value);

    assert_eq!(expression_text(&result), expression_text(&expected));
    assert!(result.content_eq(&expected));
  }

  fn type_factory<'a>(b: &AstBuilder<'a>, syntax: &str, value: &str) -> Expr<'a> {
    create_object_expression(
      b,
      vec![
        create_string_key_value_prop(b, "syntax", format!("<{}>", syntax).as_str()),
        create_string_key_value_prop(b, "value", value),
      ],
    )
  }

  #[test]
  fn angle() {
    assert_type_factory(
      "angle",
      ValueWithDefault::String("45deg".to_string()),
      "45deg",
    );
  }

  #[test]
  fn image() {
    assert_type_factory(
      "image",
      ValueWithDefault::String("url(#image)".to_string()),
      "url(#image)",
    );
  }

  #[test]
  fn integer() {
    assert_type_factory("integer", ValueWithDefault::Number(1.0), "1");
  }

  #[test]
  fn resolution() {
    let value = "96dpi";

    assert_type_factory(
      "resolution",
      ValueWithDefault::String(value.to_string()),
      value,
    );
  }

  #[test]
  fn time() {
    let value = "1s";

    assert_type_factory("time", ValueWithDefault::String(value.to_string()), value);
  }

  #[test]
  fn transform_function() {
    let value = "translateX(10px)";

    assert_type_factory(
      "transformFunction",
      ValueWithDefault::String(value.to_string()),
      value,
    );
  }

  #[test]
  fn transform_list() {
    let value = "translateX(10px)";

    assert_type_factory(
      "transformList",
      ValueWithDefault::String(value.to_string()),
      value,
    );
  }

  #[test]
  fn url() {
    let value = "url(#image)";

    assert_type_factory("url", ValueWithDefault::String(value.to_string()), value);
  }

  #[test]
  fn length_percentage() {
    assert_type_factory("lengthPercentage", ValueWithDefault::Number(0.5), "50%");

    assert_type_factory(
      "lengthPercentage",
      ValueWithDefault::String("1px".to_string()),
      "1px",
    );
  }

  /// `0px` and `0%` both mean `0`, so zero is written without a unit.
  mod a_zero_value {
    use super::*;

    #[test]
    fn keeps_no_unit_on_a_length() {
      assert_type_factory("length", ValueWithDefault::Number(0.0), "0");
    }

    #[test]
    fn keeps_no_unit_on_a_percentage() {
      assert_type_factory("percentage", ValueWithDefault::Number(0.0), "0");
    }
  }

  mod a_map_value {}

  mod the_type_factory {}
}
