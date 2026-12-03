//! The answer table a conditional merge is written out as: every combination once, keyed by
//! the conditions the runtime reads.

use stylex_ast::ast::views::as_key_value;
use stylex_oxc_ast::ast::{Expression as Expr, ObjectPropertyKind, PropertyKey};

use crate::shared::utils::core::tests::style_args::compiled;
use crate::shared::utils::core::{
  make_string_expression::make_string_expression,
  parse_nullable_style::{ResolvedArg, StyleObject},
  stylex::stylex,
};
use crate::tests::support::{builder, expr};

fn behind(test: &str, property: &str, class_name: &str) -> ResolvedArg<'static> {
  ResolvedArg::conditional(
    expr(test),
    Some(StyleObject::style(compiled(&[(property, class_name)]))),
    None,
  )
}

fn table_of(values: &[ResolvedArg]) -> (Vec<(String, String)>, String) {
  let member = match make_string_expression(&builder(), values, stylex) {
    Expr::ComputedMemberExpression(member) => member,
    other => panic!("the answer is not a computed read on a table: {other:?}"),
  };

  let answers = match &member.object {
    Expr::ObjectExpression(object) => object.properties.iter().map(answer_of).collect(),
    other => panic!("the table is not an object: {other:?}"),
  };

  let key = rendered(&member.expression);

  (answers, key)
}

/// One entry of the table, as `(key, class name)`.
fn answer_of(prop: &ObjectPropertyKind) -> (String, String) {
  let key_value = match as_key_value(prop) {
    Some(key_value) => key_value,
    None => panic!("the table holds something that is not an answer: {prop:?}"),
  };

  let key = match &key_value.key {
    PropertyKey::NumericLiteral(number) => number.value.to_string(),
    other => panic!("the answer is filed under no number: {other:?}"),
  };

  (key, rendered(&key_value.value))
}

/// An expression as text; only strings, numbers, names and the two bit-packing operators.
fn rendered(expr: &Expr) -> String {
  match expr {
    Expr::StringLiteral(text) => match text.value.as_str() {
      Some(text) => text.to_owned(),
      None => panic!("the answer spells no text"),
    },
    Expr::NumericLiteral(number) => number.value.to_string(),
    Expr::Identifier(ident) => ident.name.to_string(),
    Expr::UnaryExpression(unary) => {
      format!("{}{}", unary.operator.as_str(), rendered(&unary.argument))
    },
    Expr::BinaryExpression(binary) => format!(
      "{} {} {}",
      rendered(&binary.left),
      binary.operator.as_str(),
      rendered(&binary.right)
    ),
    Expr::ParenthesizedExpression(paren) => rendered(&paren.expression),
    other => panic!("the answer holds a shape no case names: {other:?}"),
  }
}

#[test]
fn writes_one_answer_directly_when_nothing_is_conditional() {
  let values = [ResolvedArg::style_object(StyleObject::style(compiled(&[
    ("color", "xa"),
  ])))];

  assert_eq!(
    rendered(&make_string_expression(&builder(), &values, stylex)),
    "xa"
  );
}

#[test]
fn writes_both_answers_of_one_condition() {
  let (answers, key) = table_of(&[behind("flag", "color", "xa")]);

  assert_eq!(
    answers,
    [
      ("0".to_owned(), String::new()),
      ("1".to_owned(), "xa".to_owned())
    ]
  );
  assert_eq!(key, "!!flag << 0");
}

/// So the key reads in the order the author wrote the arguments.
#[test]
fn gives_the_first_condition_the_highest_bit() {
  let (answers, key) = table_of(&[behind("p", "color", "xa"), behind("q", "margin", "xb")]);

  assert_eq!(answers.len(), 4);
  assert_eq!(key, "!!p << 1 | !!q << 0");
}

/// The table is written in walk order (first condition in the lowest bit), not key order; the
/// runtime reads by key, so only the set matters.
#[test]
fn files_each_answer_under_the_conditions_that_name_it() {
  let (mut answers, _) = table_of(&[behind("p", "color", "xa"), behind("q", "margin", "xb")]);

  answers.sort();

  assert_eq!(
    answers,
    [
      ("0".to_owned(), String::new()),
      ("1".to_owned(), "xb".to_owned()),
      ("2".to_owned(), "xa".to_owned()),
      ("3".to_owned(), "xa xb".to_owned()),
    ]
  );
}

#[test]
fn keeps_an_unconditional_style_in_every_answer() {
  let (answers, _) = table_of(&[
    ResolvedArg::style_object(StyleObject::style(compiled(&[("padding", "xc")]))),
    behind("flag", "color", "xa"),
  ]);

  assert!(
    answers.iter().all(|(_, classes)| classes.contains("xc")),
    "an answer left the unconditional style out: {answers:?}"
  );
}

#[test]
fn writes_one_answer_for_every_combination() {
  let (answers, key) = table_of(&[
    behind("p", "color", "xa"),
    behind("q", "margin", "xb"),
    behind("r", "padding", "xc"),
    behind("s", "opacity", "xd"),
  ]);

  assert_eq!(answers.len(), 16);
  assert_eq!(key, "!!p << 3 | !!q << 2 | !!r << 1 | !!s << 0");
}

/// `static_jsx_attr_from_prop` in `stylex_merge` answers nothing for a spread or computed key;
/// the invariant is asserted here where the table is built.
#[test]
fn files_every_answer_as_a_key_value_under_a_name() {
  let table = match make_string_expression(
    &builder(),
    &[behind("a", "color", "xa"), behind("b", "margin", "xb")],
    stylex,
  ) {
    Expr::ComputedMemberExpression(member) => match member.unbox().object {
      Expr::ObjectExpression(object) => object.unbox().properties,
      other => panic!("the table is not an object: {other:?}"),
    },
    other => panic!("the answer is not a read on a table: {other:?}"),
  };

  assert!(
    !table.is_empty(),
    "a table with no answer in it would say nothing"
  );

  for prop in &table {
    match prop {
      ObjectPropertyKind::ObjectProperty(_) => match as_key_value(prop) {
        Some(key_value) => assert!(
          matches!(key_value.key, PropertyKey::NumericLiteral(_)) && !key_value.computed,
          "an answer is filed under a numeric key, not {:?}",
          key_value.key
        ),
        None => panic!("an answer is a key-value prop, not {prop:?}"),
      },
      ObjectPropertyKind::SpreadProperty(_) => panic!("a table holds no spread"),
    }
  }
}
