use stylex_oxc_ast::{ast::Expression as Expr, span::GetSpan, visit::walk_mut};

use crate::StyleXTransform;
use stylex_ast::ast::convertors::normalize_expr_mut;
use stylex_enums::core::TransformationCycle;

impl<'a> StyleXTransform<'a> {
  pub(crate) fn visit_mut_expr_impl(&mut self, expr: &mut Expr<'a>) {
    if self.unsited(expr.span()) {
      return;
    }
    let normalized_expr = normalize_expr_mut(expr);

    // During Discover, rewrite compiled JSX/VDOM `sx` props and register calls for lookup:
    // React/Vue: _jsx("div", { sx: expr }) → _jsx("div", { ...stylex.props(expr) })
    // Solid.js:  _$setAttribute(el, "sx", expr) → _$spread(el, _$mergeProps(() =>
    // stylex.props(expr)), false, true)
    if self.state.cycle == TransformationCycle::Discover {
      if self.transform_sx_in_compiled_jsx(normalized_expr) {
        self.emit_log.modified_exprs.push(normalized_expr.span());
        walk_mut::walk_expression(self, expr);
        return;
      }
      if let Some(transformed) = self.transform_sx_in_solid_set_attribute(normalized_expr) {
        let span = expr.span();
        *expr = transformed;
        self.emit_log.replaced(span, expr);
        walk_mut::walk_expression(self, expr);
        return;
      }

      if let Expr::CallExpression(call_expr) = normalized_expr {
        self.state.add_call_expression(call_expr);
      }
    }

    if (self.state.cycle == TransformationCycle::TransformProducers
      || self.state.cycle == TransformationCycle::TransformConsumers)
      && let Some(value) = self.transform_call_expression(normalized_expr)
    {
      let span = expr.span();
      *expr = value;
      self.emit_log.replaced(span, expr);
      return;
    }

    walk_mut::walk_expression(self, expr);
  }
}
