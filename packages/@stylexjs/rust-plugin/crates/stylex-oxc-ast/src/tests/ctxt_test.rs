use oxc_ast::ast::{Expression, Statement};

use crate::{
  clone_keep,
  ctxt::{Ctxt, CtxtCarrier, CtxtGen, binding_id, reference_id},
  testing::{bind, es_jsx, parse_program, test_allocator},
};

#[test]
fn a_reference_shares_the_context_of_its_binding() {
  let program = parse_program("const a = 1; function f(a) { return a; } a;", es_jsx());
  bind(&program);

  let Statement::VariableDeclaration(top) = &program.body[0] else {
    panic!("not a declaration")
  };
  let top_binding = top.declarations[0].id.get_binding_identifier().unwrap();
  let Statement::ExpressionStatement(last) = &program.body[2] else {
    panic!("not an expression")
  };
  let Expression::Identifier(top_reference) = &last.expression else {
    panic!("not an identifier")
  };

  assert_eq!(binding_id(top_binding), reference_id(top_reference));
  assert_eq!(top_binding.ctxt(), Ctxt::TOP_LEVEL);

  let Statement::FunctionDeclaration(function) = &program.body[1] else {
    panic!("not a function")
  };
  let parameter = function.params.items[0]
    .pattern
    .get_binding_identifier()
    .unwrap();
  assert_ne!(parameter.ctxt(), top_binding.ctxt());
  assert_eq!(parameter.name, top_binding.name);
}

#[test]
fn an_unresolved_reference_has_the_unresolved_context() {
  let program = parse_program("x;", es_jsx());
  bind(&program);
  let Statement::ExpressionStatement(statement) = &program.body[0] else {
    panic!("not an expression")
  };
  let Expression::Identifier(reference) = &statement.expression else {
    panic!("not an identifier")
  };
  assert_eq!(reference.ctxt(), Ctxt::UNRESOLVED);
}

#[test]
fn a_kept_clone_keeps_contexts_and_a_plain_clone_empties_them() {
  use oxc_allocator::CloneIn;

  let program = parse_program("x;", es_jsx());
  bind(&program);
  let Statement::ExpressionStatement(statement) = &program.body[0] else {
    panic!("not an expression")
  };
  let allocator = test_allocator();
  let Expression::Identifier(kept) = clone_keep(&statement.expression, allocator) else {
    panic!("not an identifier")
  };
  assert_eq!(kept.ctxt(), Ctxt::UNRESOLVED);
  let Expression::Identifier(plain) = statement.expression.clone_in(allocator) else {
    panic!("not an identifier")
  };
  assert_eq!(plain.ctxt(), Ctxt::EMPTY);
}

#[test]
fn a_context_round_trips_through_its_cell() {
  let program = parse_program("x;", es_jsx());
  let Statement::ExpressionStatement(statement) = &program.body[0] else {
    panic!("not an expression")
  };
  let Expression::Identifier(reference) = &statement.expression else {
    panic!("not an identifier")
  };
  for ctxt in [Ctxt::EMPTY, Ctxt::UNRESOLVED, Ctxt(7), Ctxt(1 << 30)] {
    reference.set_ctxt(ctxt);
    assert_eq!(reference.ctxt(), ctxt);
  }
}

#[test]
fn fresh_contexts_are_distinct() {
  let mut contexts = CtxtGen::after(10);
  let first = contexts.fresh();
  let second = contexts.fresh();
  assert_ne!(first, second);
  assert!(first.as_u32() >= 10);
}
