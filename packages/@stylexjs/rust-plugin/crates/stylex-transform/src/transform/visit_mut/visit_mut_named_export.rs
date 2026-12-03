use stylex_oxc_ast::{
  alloc_keep,
  ast::{ExportFromDeclaration, ExportNamedDeclaration},
  visit::walk_mut,
};

use crate::StyleXTransform;
use stylex_enums::core::TransformationCycle;
use stylex_state::state_manager::NamedExport;

impl<'a> StyleXTransform<'a> {
  /// SWC's `visit_mut_named_export` for `export { … }`.
  pub(crate) fn visit_mut_named_export_impl(
    &mut self,
    named_export: &mut ExportNamedDeclaration<'a>,
  ) {
    if self.state.cycle == TransformationCycle::Discover {
      let kept = alloc_keep(&*named_export, self.state.allocator());
      self.state.named_exports.push(NamedExport::Local(kept));
    }

    walk_mut::walk_export_named_declaration(self, named_export);
  }

  /// SWC's `visit_mut_named_export` for `export { … } from '…'`.
  pub(crate) fn visit_mut_export_from_impl(
    &mut self,
    named_export: &mut ExportFromDeclaration<'a>,
  ) {
    if self.state.cycle == TransformationCycle::Discover {
      let kept = alloc_keep(&*named_export, self.state.allocator());
      self.state.named_exports.push(NamedExport::From(kept));
    }

    walk_mut::walk_export_from_declaration(self, named_export);
  }
}
