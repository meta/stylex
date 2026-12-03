use stylex_oxc_ast::{allocator::Vec as ArenaVec, ast::JSXAttributeItem, visit::walk_mut};

use crate::StyleXTransform;
use stylex_enums::core::TransformationCycle;

#[cfg(test)]
#[path = "tests/jsx_call_sites.rs"]
mod current_jsx_call_sites;

impl<'a> StyleXTransform<'a> {
  pub(crate) fn visit_mut_jsx_attr_or_spreads_impl(
    &mut self,
    jsx_attrs: &mut ArenaVec<'a, JSXAttributeItem<'a>>,
  ) {
    if self.state.cycle == TransformationCycle::Discover {
      for jsx_attr in jsx_attrs.iter() {
        if let JSXAttributeItem::SpreadAttribute(spread) = jsx_attr {
          self.state.seed_jsx_spread_expr(&spread.argument);
        }
      }
    }

    // Spread replacement happens in `mark_style_vars_to_keep`; here only `Discover` collects
    // spreads.
    walk_mut::walk_jsx_attribute_items(self, jsx_attrs);
  }
}
