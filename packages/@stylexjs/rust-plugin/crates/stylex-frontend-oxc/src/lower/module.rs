//! Lowering: program, module declarations, imports and exports.

use super::{LResult, Lowerer};
use swc_core::ecma::ast as ir;

impl Lowerer<'_> {
  pub(crate) fn lower_module(
    &mut self,
    program: &oxc_ast::ast::Program<'_>,
  ) -> LResult<ir::Module> {
    Err(self.unsupported("program (lowering not implemented yet)", program.span))
  }
}
