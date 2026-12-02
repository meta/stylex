use stylex_oxc_ast::ast::Expression;
use stylex_utils::hash::expr_eq;

/// An inline style's authored and rewritten expressions, as arena clones owned by no tree.
#[derive(Debug, Clone)]
pub struct InlineStyle<'a> {
  pub path: Vec<String>,
  pub original_expression: &'a Expression<'a>,
  pub expression: &'a Expression<'a>,
}

/// SWC's derived `PartialEq`: the expressions compare as nodes, spans and contexts included.
impl PartialEq for InlineStyle<'_> {
  fn eq(&self, other: &Self) -> bool {
    self.path == other.path
      && expr_eq(self.original_expression, other.original_expression)
      && expr_eq(self.expression, other.expression)
  }
}
