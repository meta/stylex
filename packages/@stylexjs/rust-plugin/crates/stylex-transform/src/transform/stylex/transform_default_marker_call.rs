use stylex_oxc_ast::{
  AstBuilder,
  ast::{CallExpression as CallExpr, Expression as Expr},
};

use crate::{
  StyleXTransform,
  shared::{
    transformers::stylex_default_marker::shared_default_marker_values,
    utils::{
      core::js_to_ast::convert_values_to_ast,
      validators::{is_default_marker_call, validate_stylex_default_marker_indent},
    },
  },
};

impl<'a> StyleXTransform<'a> {
  pub(crate) fn transform_default_marker_call(&mut self, call: &CallExpr<'a>) -> Option<Expr<'a>> {
    let is_default_marker_call = is_default_marker_call(call, &self.state);

    if is_default_marker_call {
      validate_stylex_default_marker_indent(call, &mut self.state);

      let marker_values = shared_default_marker_values(&mut self.state);

      Some(convert_values_to_ast(
        &AstBuilder::new(self.state.allocator()),
        &marker_values,
      ))
    } else {
      None
    }
  }
}
