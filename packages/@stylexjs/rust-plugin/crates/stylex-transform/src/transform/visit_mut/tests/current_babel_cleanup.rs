//! Current Babel cleanup is limited to remembered StyleX namespaces.
use crate::transform::tests::prelude::{resolved_module, test_transform};
use stylex_oxc_ast::{
  ast::{BindingPattern, CallExpression, Statement},
  visit::{Visit, walk},
};

fn names(source: &str) -> Vec<String> {
  let mut program = resolved_module(source);
  let mut transform = test_transform(|builder| builder.with_dev(false).with_debug(false));
  transform.transform_program(&mut program);
  program
    .body
    .iter()
    .filter_map(|item| match item {
      Statement::VariableDeclaration(var) => Some(var),
      _ => None,
    })
    .flat_map(|var| var.declarations.iter())
    .filter_map(|decl| match &decl.id {
      BindingPattern::BindingIdentifier(name) => Some(name.name.to_string()),
      _ => None,
    })
    .collect()
}

#[test]
fn current_babel_cleanup_retains_ordinary_bindings_after_props_inline() {
  // Current Babel keeps the authored constant and result binding, but removes the remembered
  // styles declaration once the props call is inlined.
  let result = names(
    "import * as stylex from '@stylexjs/stylex';const borderRadius=2;const styles=stylex.create({root:{color:'red'}});const classnames=stylex.props(styles.root);",
  );
  assert_eq!(result, vec!["borderRadius", "classnames"]);
}

#[test]
fn current_babel_cleanup_keeps_style_references_from_retained_array_binding() {
  // Inlining an array use does not delete the author's array, so it keeps the namespace live.
  let result = names(
    "import * as stylex from '@stylexjs/stylex';const styles=stylex.create({root:{color:'red'}});const base=[styles.root];stylex.props(base);",
  );
  assert_eq!(result, vec!["styles", "base"]);
}

#[test]
fn current_babel_cleanup_never_hoists_compiled_objects_with_local_references() {
  let result = names(
    "import * as stylex from '@stylexjs/stylex';const styles=stylex.create({root:{display:'flex'}});function Foo(className){return stylex.props(styles.root,className&&{$$css:true,__:className});}",
  );
  assert_eq!(result, vec!["styles"]);
}

#[test]
fn current_babel_cleanup_retains_shadowed_namespace_calls_without_compiling_them() {
  let mut program = resolved_module(
    "import * as stylex from '@stylexjs/stylex';function Foo(stylex){const styles=stylex.create({root:{color:'red'}});return stylex.props(styles.root);}",
  );
  let mut transform = test_transform(|builder| builder.with_dev(false).with_debug(false));
  transform.transform_program(&mut program);
  assert!(transform.state.reported_rules().is_empty());
  struct Calls(usize);
  impl<'a> Visit<'a> for Calls {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
      self.0 += 1;
      walk::walk_call_expression(self, call);
    }
  }
  let mut calls = Calls(0);
  calls.visit_program(&program);
  assert_eq!(calls.0, 2);
}

#[test]
fn current_babel_cleanup_retains_unrelated_unused_binding_without_styles() {
  assert_eq!(
    names("import * as stylex from '@stylexjs/stylex';const untouched=2;"),
    vec!["untouched"]
  );
}
