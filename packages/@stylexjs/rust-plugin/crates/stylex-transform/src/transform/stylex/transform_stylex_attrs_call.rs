use stylex_oxc_ast::ast::{CallExpression as CallExpr, Expression as Expr};

use crate::{
  StyleXTransform,
  shared::utils::{
    core::{attrs::attrs, stylex_merge::stylex_merge},
    validators::is_attrs_call,
  },
  transform::stylex::transform_stylex_create_call::hoist_expression,
};

impl<'a> StyleXTransform<'a> {
  pub(crate) fn transform_stylex_attrs_call(
    &mut self,
    call: &mut CallExpr<'a>,
  ) -> Option<Expr<'a>> {
    let is_attrs_call = is_attrs_call(call, &self.state);

    if is_attrs_call {
      let merged = stylex_merge(call, attrs, hoist_expression, true, &mut self.state);
      self.merged(call, merged.is_some());
      return merged;
    }

    None
  }
}
