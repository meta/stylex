//! Lowering: expressions.

use super::{LResult, Lowerer};
use swc_core::ecma::ast as ir;

impl Lowerer<'_> {
  pub(crate) fn lower_expr(&mut self, expr: &oxc_ast::ast::Expression<'_>) -> LResult<ir::Expr> {
    use oxc_span::GetSpan;
    Err(self.unsupported("expression (lowering not implemented yet)", expr.span()))
  }
}
