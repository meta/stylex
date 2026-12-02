//! Shared test helper for parsing source into an expression.

use stylex_oxc_ast::{ast::Expression, span::SourceType, testing::parse_expr_under};

/// ECMAScript with JSX, which is the grammar the compiler reads.
pub(crate) fn es_jsx() -> SourceType {
  stylex_oxc_ast::testing::es_jsx()
}

/// Parses one expression under `source_type`, panicking if the parser rejects it or reads it
/// only in part. Module context, so `await` is an await expression.
pub(crate) fn parse_expr(source: &str, source_type: SourceType) -> Expression<'static> {
  parse_expr_under(source, source_type)
}

mod tests {
  use super::{es_jsx, parse_expr};
  use stylex_oxc_ast::ast::Expression;

  #[test]
  fn reads_a_top_level_await_as_an_await_expression() {
    assert!(matches!(
      parse_expr("await p", es_jsx()),
      Expression::AwaitExpression(_)
    ));
  }

  #[test]
  #[should_panic(expected = "failed to parse `'a' b`")]
  fn refuses_a_source_that_the_parser_reads_only_in_part() {
    parse_expr("'a' b", es_jsx());
  }

  #[test]
  fn reads_a_source_with_trailing_space_in_full() {
    assert!(matches!(
      parse_expr("('a' in b)  \n", es_jsx()),
      Expression::ParenthesizedExpression(_)
    ));
  }
}
