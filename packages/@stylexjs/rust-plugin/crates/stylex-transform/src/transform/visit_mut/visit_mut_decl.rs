use stylex_oxc_ast::{ast::Declaration, visit::walk_mut};

use crate::StyleXTransform;

impl<'a> StyleXTransform<'a> {
  pub(crate) fn visit_mut_decl_impl(&mut self, decl: &mut Declaration<'a>) {
    match &decl {
      Declaration::ClassDeclaration(class_decl) => {
        if let Some(ident) = &class_decl.id {
          self.state.add_class_name_declaration(ident);
        }
      },
      Declaration::FunctionDeclaration(fn_decl) => {
        if let Some(ident) = &fn_decl.id {
          self.state.add_function_name_declaration(ident);
        }
      },
      _ => {},
    }

    walk_mut::walk_declaration(self, decl);
  }
}
