//! The reader that finds the same-group names a function value depends on. A private name
//! only parses inside a class, so that case reads a whole program.

use stylex_oxc_ast::{
  testing::{es_jsx, parse_program},
  visit::Visit,
};

use super::DependencyVisitor;
use crate::tests::support::expr;

fn collector() -> DependencyVisitor<'static> {
  DependencyVisitor {
    export_name: "vars",
    deps: Default::default(),
  }
}

fn sorted(collector: DependencyVisitor<'_>) -> Vec<String> {
  let mut names: Vec<String> = collector.deps.iter().map(|dep| dep.to_string()).collect();
  names.sort();
  names
}

/// The names the reader finds in the expression `code`, sorted.
fn dependencies_of(code: &str) -> Vec<String> {
  let mut collector = collector();
  collector.visit_expression(expr(code));
  sorted(collector)
}

#[test]
fn reads_a_dotted_name_and_a_string_in_brackets() {
  assert_eq!(dependencies_of("vars.text"), vec!["text".to_string()]);
  assert_eq!(
    dependencies_of("vars['background']"),
    vec!["background".to_string()]
  );
}

#[test]
fn reads_no_name_from_a_private_member() {
  let program = parse_program("class C { #hidden; m() { vars.#hidden; } }", es_jsx());
  let mut collector = collector();
  collector.visit_program(&program);

  assert!(sorted(collector).is_empty());
}

#[test]
fn reads_a_name_nested_under_another_member() {
  assert_eq!(
    dependencies_of("vars.palette.text"),
    vec!["palette".to_string()]
  );
}
