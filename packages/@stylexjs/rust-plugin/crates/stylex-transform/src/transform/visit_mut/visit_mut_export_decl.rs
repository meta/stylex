use stylex_oxc_ast::{
  IdentLike,
  ast::{Declaration, ExportDeclaration},
  visit::walk_mut,
};

use crate::StyleXTransform;
use stylex_enums::core::TransformationCycle;

impl<'a> StyleXTransform<'a> {
  /// SWC's `visit_mut_export_decl`: `export const …`, `export function …`.
  pub(crate) fn visit_mut_export_decl_impl(&mut self, export_decl: &mut ExportDeclaration<'a>) {
    if self.state.cycle == TransformationCycle::Discover
      && let Declaration::VariableDeclaration(var_decl) = &export_decl.declaration
    {
      for decl in &var_decl.declarations {
        if let Some(ident) = decl.id.get_binding_identifier() {
          self.state.roots.insert(ident.to_id());
        }
      }
    }

    walk_mut::walk_export_declaration(self, export_decl);
  }
}
