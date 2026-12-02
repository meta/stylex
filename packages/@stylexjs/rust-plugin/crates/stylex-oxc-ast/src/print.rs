//! Printing nodes to text with `oxc_codegen`, for keys and fallbacks.
//!
//! Not the emitter: output the compiler writes goes through the front end's
//! printer, which keeps SWC's layout. This text only has to be the same for
//! the same node.

use oxc_ast::ast::Expression;
use oxc_codegen::Codegen;

/// `expr` as JavaScript text.
pub fn expression_text(expr: &Expression<'_>) -> String {
  let mut codegen = Codegen::new();
  codegen.print_expression(expr);
  codegen.into_source_text()
}

/// Any expression node (a call, a member expression) as JavaScript text.
pub fn expression_node_text<T: oxc_codegen::GenExpr>(node: &T) -> String {
  let mut codegen = Codegen::new();
  node.print_expr(
    &mut codegen,
    oxc_syntax::precedence::Precedence::Lowest,
    oxc_codegen::Context::empty(),
  );
  codegen.into_source_text()
}
