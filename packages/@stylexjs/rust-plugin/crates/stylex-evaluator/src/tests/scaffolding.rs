//! Provides test threads, parser fixtures and nested literals.

use stylex_oxc_ast::{
  allocator::Allocator,
  ast::{Expression, Program},
  testing::{self, es_jsx, test_allocator, ts},
};

/// A 1 MiB thread avoids sub-megabyte guard-page constraints.
pub(crate) const SMALL_THREAD: usize = 1024 * 1024;

/// Stack space for deeply recursive fixture parsing and AST drop.
pub(crate) const LARGE_THREAD: usize = 256 * 1024 * 1024;

pub(crate) fn nested_literal(levels: usize) -> String {
  "[".repeat(levels) + "'x'" + &"]".repeat(levels)
}

/// Runs `case` on a thread of `stack` bytes and resumes any panic in the caller.
pub(crate) fn on_a_thread_of<R: Send + 'static>(
  stack: usize,
  case: impl FnOnce() -> R + Send + 'static,
) -> R {
  let started = std::thread::Builder::new().stack_size(stack).spawn(case);

  match started {
    Ok(thread) => match thread.join() {
      Ok(answer) => answer,
      Err(panic) => std::panic::resume_unwind(panic),
    },
    Err(error) => panic!("could not start the thread the case runs on: {}", error),
  }
}

/// Gives fixture parse/walk per-level stack space without changing fold limits.
pub(crate) fn on_a_stack_for<R>(
  levels: usize,
  bytes_per_level: usize,
  work: impl FnOnce() -> R,
) -> R {
  let claim = levels
    .saturating_mul(bytes_per_level)
    .saturating_add(1024 * 1024);
  stacker::maybe_grow(claim, claim, work)
}

/// Parses one expression of a module with JSX in a fresh leaked arena.
/// Identifiers carry no contexts, like SWC's parser output before a resolver.
pub(crate) fn parse_expr(source: &str) -> Expression<'static> {
  parse_expr_in(test_allocator(), source)
}

/// [`parse_expr`] in a given arena.
pub(crate) fn parse_expr_in<'a>(allocator: &'a Allocator, source: &str) -> Expression<'a> {
  fixture_parser_on_stack(|| testing::parse_expr_in(allocator, source, es_jsx()))
}

/// Parses one TypeScript expression.
pub(crate) fn parse_ts_expr(source: &str) -> Expression<'static> {
  parse_ts_expr_in(test_allocator(), source)
}

/// [`parse_ts_expr`] in a given arena.
pub(crate) fn parse_ts_expr_in<'a>(allocator: &'a Allocator, source: &str) -> Expression<'a> {
  fixture_parser_on_stack(|| testing::parse_expr_in(allocator, source, ts()))
}

/// Parses a module with JSX in a given arena.
pub(crate) fn parse_module_in<'a>(allocator: &'a Allocator, source: &str) -> Program<'a> {
  fixture_parser_on_stack(|| testing::parse_program_in(allocator, source, es_jsx()))
}

// Unchecked fixture-parser recursion requires the production parser's dedicated stack envelope.
const FIXTURE_PARSE_STACK: usize = 256 * 1024 * 1024;

fn fixture_parser_on_stack<R>(work: impl FnOnce() -> R) -> R {
  // Claim the whole parser stage. Recursive parsing cannot request growth per level.
  stacker::maybe_grow(FIXTURE_PARSE_STACK, FIXTURE_PARSE_STACK, work)
}

mod tests {
  use super::{FIXTURE_PARSE_STACK, fixture_parser_on_stack, on_a_thread_of, parse_expr};
  use stylex_oxc_ast::ast::Expression;

  #[test]
  fn fixture_parser_uses_a_dedicated_segment_before_recursive_descent() {
    let room = on_a_thread_of(1536 * 1024, || {
      fixture_parser_on_stack(stacker::remaining_stack)
    });
    if let Some(bytes) = room {
      assert!(
        bytes >= FIXTURE_PARSE_STACK / 2,
        "fixture parsing inherited only {bytes} bytes from the caller"
      );
    }
  }

  #[test]
  fn fixture_parser_returns_to_the_callers_stack_before_evaluation() {
    on_a_thread_of(1536 * 1024, || {
      let before = stacker::remaining_stack();
      let expression = parse_expr("'a'");
      let after = stacker::remaining_stack();
      assert!(matches!(expression, Expression::StringLiteral(_)));
      if let (Some(before), Some(after)) = (before, after) {
        assert!(before.abs_diff(after) < 16 * 1024);
      }
    });
  }

  #[test]
  fn reads_a_top_level_await_as_an_await_expression() {
    assert!(matches!(
      parse_expr("await p"),
      Expression::AwaitExpression(_)
    ));
  }

  #[test]
  #[should_panic(expected = "failed to parse `'a' b`")]
  fn refuses_a_source_that_the_parser_reads_only_in_part() {
    parse_expr("'a' b");
  }
}
