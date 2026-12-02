//! Parses source text into the oxc AST nodes this crate's unit tests take.
//!
//! Every fixture lives in a leaked arena, so its nodes are `'static` and can be
//! handed around like owned values.

use stylex_oxc_ast::{
  AstBuilder,
  allocator::Allocator,
  ast::{Expression, ObjectExpression, Program},
  testing::{es_jsx, parse_expr, parse_program, test_allocator},
};

/// The arena fixtures are parsed into: one leaked arena per call.
pub(crate) fn allocator() -> &'static Allocator {
  test_allocator()
}

/// A builder over a fresh leaked arena.
pub(crate) fn builder() -> AstBuilder<'static> {
  AstBuilder::new(test_allocator())
}

/// The module `code` spells, with no binding contexts. Panics when the text
/// does not parse.
pub(crate) fn module(code: &str) -> Program<'static> {
  parse_program(code, es_jsx())
}

/// The expression `code` spells, leaked so readers can hold it for the
/// arena's life. `{` starts an object; parentheses the text writes are kept.
pub(crate) fn expr(code: &str) -> &'static Expression<'static> {
  Box::leak(Box::new(parse_expr(code)))
}

/// The folded value an evaluated expression stands for, converted as the transform converts it.
pub(crate) fn value(code: &str) -> stylex_values::Node {
  stylex_ast::ast::values::Numbering::default().node(expr(code))
}

/// The object literal `code` spells.
pub(crate) fn object(code: &str) -> &'static ObjectExpression<'static> {
  match expr(code) {
    Expression::ObjectExpression(object) => object,
    other => panic!("the fixture {code} is not an object literal: {other:?}"),
  }
}

/// The key-value properties of the object literal `code`, in order. Panics on
/// anything else (spreads, shorthands, methods).
pub(crate) fn key_values(code: &str) -> Vec<&'static stylex_oxc_ast::ast::ObjectProperty<'static>> {
  object(code)
    .properties
    .iter()
    .map(|prop| match stylex_ast::ast::views::as_key_value(prop) {
      Some(key_value) => key_value,
      None => panic!("the fixture {code} holds a property that is not a key-value pair"),
    })
    .collect()
}
