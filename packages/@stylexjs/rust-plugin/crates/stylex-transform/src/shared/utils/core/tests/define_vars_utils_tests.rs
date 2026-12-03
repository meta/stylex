//! The CSS a variable group is written out as.

use stylex_ast::ast::values::Numbering;
use stylex_enums::{css_syntax::CSSSyntax, value_with_default::ValueWithDefault};
use stylex_state::types::{ClassPathsInNamespace, InjectableStylesMap};
use stylex_structures::base_css_type::BaseCSSType;
use stylex_types::enums::data_structures::injectable_style::InjectableStyleKind;
use stylex_utils::collections::FxIndexMap as IndexMap;
use stylex_values::Node;

use crate::shared::utils::core::define_vars_utils::{DefinedVar, collect_vars_by_at_rules};
use crate::tests::support::expr;

/// A variable's value, folded from `code`, and its declared type.
struct Variable(Node, Option<BaseCSSType>);

impl Variable {
  fn defined(&self) -> DefinedVar<'_> {
    DefinedVar {
      hash_name: "xhash".to_owned(),
      value: &self.0,
      css_type: self.1.clone(),
    }
  }
}

fn variable(code: &str) -> Variable {
  Variable(Numbering::default().node(expr(code)), None)
}

fn typed_variable(code: &str, value: ValueWithDefault) -> Variable {
  Variable(
    Numbering::default().node(expr(code)),
    Some(BaseCSSType {
      value,
      syntax: CSSSyntax::Color,
    }),
  )
}

/// The declarations the value writes, keyed by the at-rule they belong under.
fn collect(value: &Variable) -> ClassPathsInNamespace {
  let mut collection = ClassPathsInNamespace::default();

  collect_vars_by_at_rules(
    &"cornerRadius".to_owned(),
    &value.defined(),
    &mut collection,
    &[],
    &mut InjectableStylesMap::default(),
  );

  collection
}

/// The author is told about the missing `default` by name.
#[test]
#[should_panic(expected = "cornerRadius")]
fn refuses_an_object_that_names_no_default() {
  collect(&variable("{ '@media print': '0px' }"));
}

#[test]
#[should_panic(expected = "Expected a CSS custom property (variable) reference.")]
fn refuses_a_literal_that_spells_no_text() {
  collect(&variable("/re/"));
}

#[test]
fn writes_nothing_for_a_value_that_did_not_fold() {
  assert!(collect(&variable("a + b")).is_empty());
}

#[test]
fn reads_the_initial_value_through_a_nested_default() {
  let mut inner: IndexMap<String, ValueWithDefault> = IndexMap::default();

  inner.insert("default".to_owned(), ValueWithDefault::Number(8.0));

  let mut outer: IndexMap<String, ValueWithDefault> = IndexMap::default();

  outer.insert("default".to_owned(), ValueWithDefault::Map(inner));

  let mut typed_variables = InjectableStylesMap::default();

  collect_vars_by_at_rules(
    &"colour".to_owned(),
    &typed_variable("'red'", ValueWithDefault::Map(outer)).defined(),
    &mut ClassPathsInNamespace::default(),
    &[],
    &mut typed_variables,
  );

  assert!(match typed_variables["xhash"].as_ref() {
    InjectableStyleKind::Regular(style) => style.ltr.ends_with("initial-value: 8 }"),
    other => panic!("the variable records no declared syntax: {other:?}"),
  });
}

#[test]
#[should_panic(expected = "CSS type requires a default value but none was provided.")]
fn refuses_a_declared_syntax_that_names_no_default() {
  collect(&typed_variable(
    "'red'",
    ValueWithDefault::Map(IndexMap::default()),
  ));
}

#[test]
#[should_panic(expected = "Value must be a map")]
fn refuses_a_declared_syntax_that_names_no_values() {
  collect(&typed_variable(
    "'red'",
    ValueWithDefault::String("red".to_owned()),
  ));
}

/// Nested at-rules join in upstream's bare `.sort()` order (UTF-16 code units), so a
/// supplementary character (a surrogate pair) sorts before U+E000.
#[test]
fn nested_at_rules_join_in_utf16_order() {
  let collection = collect(&variable(
    "{ default: '1px', '@media (a:\u{E000})': { default: '2px', '@media (a:\u{1F600})': '3px' } }",
  ));
  let keys: Vec<&String> = collection.keys().collect();

  assert_eq!(keys.len(), 3, "{keys:?}");
  assert!(
    keys
      .iter()
      .any(|key| key.starts_with("@media (a:\u{1F600})") && key.ends_with("@media (a:\u{E000})")),
    "{keys:?}"
  );
}
