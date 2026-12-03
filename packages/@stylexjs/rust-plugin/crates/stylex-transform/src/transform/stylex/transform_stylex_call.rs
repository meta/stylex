use stylex_oxc_ast::ast::{CallExpression as CallExpr, Expression as Expr};

use crate::{
  StyleXTransform,
  shared::utils::core::{stylex::stylex, stylex_merge::stylex_merge},
  transform::stylex::transform_stylex_create_call::hoist_expression,
};

impl<'a> StyleXTransform<'a> {
  /// The merge a bare `stylex(...)` call compiles to, or `None` if the call is not one.
  pub(crate) fn transform_stylex_call(&mut self, call: &mut CallExpr<'a>) -> Option<Expr<'a>> {
    if let Expr::Identifier(ident) = &call.callee
      && self.state.matches_namespace(&**ident)
    {
      let merged = stylex_merge(call, stylex, hoist_expression, false, &mut self.state);
      self.merged(call, merged.is_some());
      return merged;
    }

    None
  }

  /// Logs a merge that left the call in place: its arguments may have been rewritten
  /// (hoisted compiled objects), which no other log entry describes.
  pub(crate) fn merged(&mut self, call: &CallExpr<'a>, replaced: bool) {
    if !replaced {
      self.emit_log.touch(call.span);
    }
  }
}
