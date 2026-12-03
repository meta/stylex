use std::{env, path::PathBuf};

use path_clean::PathClean;
use stylex_oxc_ast::{
  AstBuilder, Ctxt, CtxtCarrier, DUMMY_SP,
  ast::{BindingPattern, Expression, IdentifierReference, VariableDeclarator},
  testing::{parse_expr, test_allocator},
};

use stylex_ast::ast::convertors::create_string_expr;
use stylex_ast::ast::factories::{
  arena_box, create_binding_ident, create_ident, create_object_expression,
};
use stylex_structures::stylex_state_options::StyleXStateOptions;

use crate::state_manager::StateManager;

/// A builder over a fresh arena that lives for the rest of the process.
pub(super) fn builder() -> &'static AstBuilder<'static> {
  Box::leak(Box::new(AstBuilder::new(test_allocator())))
}

/// One expression, parsed. Parentheses around it are dropped.
pub(super) fn expr(code: &str) -> Expression<'static> {
  match parse_expr(code) {
    Expression::ParenthesizedExpression(paren) => paren.unbox().expression,
    other => other,
  }
}

/// [`expr`], moved into an arena.
pub(super) fn expr_ref(code: &str) -> &'static Expression<'static> {
  test_allocator().alloc(expr(code))
}

pub(super) fn make_var_declarator(
  name: &str,
  init: Expression<'static>,
) -> VariableDeclarator<'static> {
  declarator(name, Some(init))
}

pub(super) fn make_var_declarator_no_init(name: &str) -> VariableDeclarator<'static> {
  declarator(name, None)
}

fn declarator(name: &str, init: Option<Expression<'static>>) -> VariableDeclarator<'static> {
  let b = builder();
  VariableDeclarator::new(
    DUMMY_SP,
    BindingPattern::BindingIdentifier(arena_box(b, create_binding_ident(b, name))),
    None,
    init,
    false,
    b,
  )
}

pub(super) fn test_state() -> StateManager<'static> {
  StateManager::for_test(test_allocator(), None, StyleXStateOptions::default())
}

/// A reference to `name` with the context `ctxt`.
pub(super) fn ident_at(name: &str, ctxt: u32) -> IdentifierReference<'static> {
  let ident = create_ident(builder(), name);
  ident.set_ctxt(Ctxt::from_u32(ctxt));
  ident
}

pub(super) fn ident(name: &str) -> IdentifierReference<'static> {
  ident_at(name, 0)
}

pub(super) fn string_expr(value: &str) -> Expression<'static> {
  create_string_expr(builder(), value)
}

pub(super) fn object_expr() -> Expression<'static> {
  create_object_expression(builder(), vec![])
}

pub(super) fn fixture_path(name: &str) -> PathBuf {
  match env::current_dir() {
    Ok(dir) => dir.join("src/tests/fixtures").join(name).clean(),
    Err(error) => panic!("the working directory could not be read: {error}"),
  }
}
