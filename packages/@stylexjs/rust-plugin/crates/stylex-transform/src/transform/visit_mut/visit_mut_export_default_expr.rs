use stylex_oxc_ast::{
  ast::{ExportDefaultDeclaration, ExportDefaultDeclarationKind},
  span::GetSpan,
  visit::walk_mut,
};

use crate::StyleXTransform;
use stylex_ast::ast::convertors::normalize_expr_mut;
use stylex_enums::core::TransformationCycle;

impl<'a> StyleXTransform<'a> {
  /// SWC's `visit_mut_export_default_expr`: `export default <expression>`. A default exported
  /// function or class declaration (SWC's `ExportDefaultDecl`) is walked as usual.
  pub(crate) fn visit_mut_export_default_expr_impl(
    &mut self,
    export_default: &mut ExportDefaultDeclaration<'a>,
  ) {
    if !export_default.declaration.is_expression() {
      walk_mut::walk_export_default_declaration(self, export_default);
      return;
    }

    if self.state.cycle == TransformationCycle::Discover {
      walk_mut::walk_export_default_declaration(self, export_default);
      return;
    }

    if self.state.cycle == TransformationCycle::TransformProducers
      || self.state.cycle == TransformationCycle::TransformConsumers
    {
      let expr = export_default.declaration.to_expression_mut();
      let normalized_expr = normalize_expr_mut(expr);

      if let Some(value) = self.transform_call_expression(normalized_expr) {
        let span = expr.span();
        export_default.declaration = ExportDefaultDeclarationKind::from(value);
        self
          .emit_log
          .replaced(span, export_default.declaration.to_expression());

        return;
      }

      // Visit children: the call may be nested, e.g. `export default wrap(stylex.create({ … }))`.
      walk_mut::walk_export_default_declaration(self, export_default);
    }
  }
}
