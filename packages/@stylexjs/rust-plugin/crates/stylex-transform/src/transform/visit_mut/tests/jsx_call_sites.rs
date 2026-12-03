//! A JSX spread record must never divert an ordinary call of the same shape.
use crate::transform::tests::prelude::{resolved_module, test_transform};
use stylex_oxc_ast::{
  ast::{CallExpression, Expression, Statement},
  visit::{Visit, walk},
};

struct PropsCalls(usize);
impl<'a> Visit<'a> for PropsCalls {
  fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
    if matches!(&call.callee, Expression::StaticMemberExpression(member) if member.property.name == "props")
    {
      self.0 += 1;
    }
    walk::walk_call_expression(self, call);
  }
}
fn remaining(source: &str) -> (usize, bool) {
  let mut program = resolved_module(source);
  let mut transform = test_transform(|builder| builder.with_dev(false).with_debug(false));
  transform.transform_program(&mut program);
  let mut calls = PropsCalls(0);
  calls.visit_program(&program);
  let declaration = program.body.iter().any(|item| {
    matches!(item, Statement::VariableDeclaration(vars) if vars.declarations.iter().any(|decl| decl.id.get_binding_identifier().is_some_and(|id| id.name == "d0")))
  });
  (calls.0, declaration)
}
#[test]
fn jsx_call_site_identity_does_not_divert_an_earlier_ordinary_props_call() {
  let prefix = "import * as stylex from '@stylexjs/stylex';export function C1(){return stylex.props(d0.a);}const d0=stylex.create({a:{color:'blue'},b:{color:'red'}});";
  for consumer in [
    "export const C0=()=> <div sx={d0.a}/>;",
    "export const C0=()=> <div {...stylex.props(d0.a)}/>;",
    "export const C0=()=> <div sx={d0.b}/>;",
    "",
  ] {
    assert_eq!(
      remaining(&format!("{prefix}{consumer}")),
      (0, false),
      "consumer {consumer}"
    );
  }
}
#[test]
fn jsx_call_site_identity_keeps_multiple_equal_spreads_local_to_their_sites() {
  let source = "import * as stylex from '@stylexjs/stylex';const d0=stylex.create({a:{color:'blue'}});export const C0=()=> <><div sx={d0.a}/><div {...stylex.props(d0.a)}/></>;export function C1(){return stylex.props(d0.a);}";
  assert_eq!(remaining(source), (0, false));
}
