//! Shared by the transform's test files: a parse matching the compiler's, and a transform built
//! over it.

use stylex_oxc_ast::{
  allocator::Allocator,
  ast::Program,
  testing::{bind, parse_program_in, test_allocator, ts, tsx},
};

use crate::{StyleXTransform, StyleXTransformBuilder};

/// Parses `code` as TSX in `allocator` and binds it, as the front end does before the StyleX
/// pass, so identifiers carry binding contexts. TSX reads every module a case here writes.
pub(crate) fn resolved_module_in(allocator: &'static Allocator, code: &str) -> Program<'static> {
  let program = parse_program_in(allocator, code, tsx());
  bind(&program);
  program
}

/// [`resolved_module_in`] over a fresh leaked arena.
pub(crate) fn resolved_module(code: &str) -> Program<'static> {
  resolved_module_in(test_allocator(), code)
}

/// The same over TypeScript without JSX, the only syntax that reads `<any>value` casts.
pub(crate) fn resolved_ts_module(code: &str) -> Program<'static> {
  let program = parse_program_in(test_allocator(), code, ts());
  bind(&program);
  program
}

/// A transform built for a test over `allocator`, with `customize` applied to its builder.
pub(crate) fn test_transform_in(
  allocator: &'static Allocator,
  customize: impl FnOnce(StyleXTransformBuilder) -> StyleXTransformBuilder,
) -> StyleXTransform<'static> {
  customize(StyleXTransform::test()).build(allocator)
}

/// [`test_transform_in`] over a fresh leaked arena.
pub(crate) fn test_transform(
  customize: impl FnOnce(StyleXTransformBuilder) -> StyleXTransformBuilder,
) -> StyleXTransform<'static> {
  test_transform_in(test_allocator(), customize)
}
